#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>

// Blood 0.0.22 cannot use objc's external ClassBuilder (requires std.Unsafe).
// Keep block lifetimes and the main run loop here; return +0 objects, +1 CG images.
@interface CueReply : NSObject
@property(atomic) BOOL done;
@property(nonatomic, strong) id value;
@property(nonatomic, strong) NSError *error;
@end

@implementation CueReply
- (void)finish:(id)value error:(NSError *)error {
    dispatch_async(dispatch_get_main_queue(), ^{
        self.value = value;
        self.error = error;
        self.done = YES;
    });
}
- (id)wait:(NSError **)error {
    while (!self.done) {
        @autoreleasepool { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, true); }
    }
    if (error) *error = self.error;
    return self.value;
}
@end

CueReply *cue_content(BOOL visible) {
    CueReply *reply = [CueReply new];
    [SCShareableContent getShareableContentExcludingDesktopWindows:visible
        onScreenWindowsOnly:visible completionHandler:^(SCShareableContent *content, NSError *error) {
            [reply finish:content error:error];
        }];
    return reply;
}

id cue_wait(CueReply *reply, NSError **error) {
    return [reply wait:error];
}

CGImageRef cue_shot(SCContentFilter *filter, SCStreamConfiguration *config, NSError **error) {
    CueReply *reply = [CueReply new];
    [SCScreenshotManager captureImageWithFilter:filter configuration:config
        completionHandler:^(CGImageRef image, NSError *err) {
            [reply finish:(__bridge id)image error:err];
        }];
    return CGImageRetain((__bridge CGImageRef)[reply wait:error]);
}

static dispatch_source_t interrupt;
static CueReply *pendingLine;

void cue_interrupt(void) {
    signal(SIGINT, SIG_IGN);
    interrupt = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGINT, 0, dispatch_get_main_queue());
    dispatch_source_set_event_handler(interrupt, ^{ [pendingLine finish:nil error:nil]; });
    dispatch_resume(interrupt);
}

NSString *cue_line(void) {
    CueReply *reply = pendingLine = [CueReply new];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        char *buf = NULL;
        size_t cap = 0;
        ssize_t n = getline(&buf, &cap, stdin);
        NSString *s = n < 0 ? nil : [[NSString alloc] initWithBytes:buf length:n encoding:NSUTF8StringEncoding];
        free(buf);
        [reply finish:s error:nil];
    });
    NSString *line = [reply wait:NULL];
    pendingLine = nil;
    return line;
}

@interface CueClock : NSObject
@property(nonatomic) BOOL paused;
@property(nonatomic) double offset;
@end
@implementation CueClock
@end

CueClock *cue_clock(void) { return [CueClock new]; }

void cue_update(CueClock *clock, BOOL paused, double offset) {
    @synchronized (clock) {
        clock.paused = paused;
        clock.offset = offset;
    }
}

typedef void (*SampleHandler)(void *, CMSampleBufferRef, NSInteger, double);

@interface CueOutput : NSObject <SCStreamOutput, SCStreamDelegate, AVCaptureVideoDataOutputSampleBufferDelegate, AVCaptureAudioDataOutputSampleBufferDelegate>
@property(nonatomic, strong) dispatch_queue_t queue;
@property(nonatomic, strong) CueClock *clock;
@property(nonatomic, strong) NSMutableData *storage;
@property(nonatomic) SampleHandler handler;
@property(nonatomic, weak) AVCaptureOutput *phoneAudio;
@property(nonatomic, weak) AVCaptureOutput *microphone;
@end

@implementation CueOutput
- (void)submit:(CMSampleBufferRef)sample kind:(NSInteger)kind {
    if (!CMSampleBufferIsValid(sample)) return;
    @autoreleasepool {
        double offset;
        @synchronized (self.clock) {
            if (self.clock.paused) return;
            offset = self.clock.offset;
        }
        self.handler(self.storage.mutableBytes, sample, kind, offset);
    }
}
- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)sample ofType:(SCStreamOutputType)type {
    if (type == SCStreamOutputTypeScreen) {
        NSArray *attachments = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(sample, false);
        NSNumber *status = [attachments.firstObject objectForKey:SCStreamFrameInfoStatus];
        if (!status || status.integerValue != SCFrameStatusComplete) return;
    }
    [self submit:sample kind:type];
}
- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    NSDictionary *warning = @{@"event": @"warning", @"message": [@"Capture stream stopped: " stringByAppendingString:error.localizedDescription]};
    NSMutableData *line = [[NSJSONSerialization dataWithJSONObject:warning options:0 error:nil] mutableCopy];
    [line appendBytes:"\n" length:1];
    [NSFileHandle.fileHandleWithStandardOutput writeData:line];
}
- (void)captureOutput:(AVCaptureOutput *)output didOutputSampleBuffer:(CMSampleBufferRef)sample fromConnection:(AVCaptureConnection *)connection {
    [self submit:sample kind:output == self.phoneAudio ? 1 : output == self.microphone ? 2 : 0];
}
@end

CueOutput *cue_output(CueClock *clock, SampleHandler handler, size_t size) {
    CueOutput *sink = [CueOutput new];
    sink.clock = clock;
    sink.queue = dispatch_queue_create("studio.capture", dispatch_queue_attr_make_with_qos_class(
        DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0));
    sink.handler = handler;
    sink.storage = [NSMutableData dataWithLength:size];
    return sink;
}

void *cue_storage(CueOutput *sink) { return sink.storage.mutableBytes; }
void cue_drain(CueOutput *sink) { dispatch_sync(sink.queue, ^{}); }

NSError *cue_stream(SCStream *stream, BOOL start) {
    CueReply *reply = [CueReply new];
    void (^done)(NSError *) = ^(NSError *error) { [reply finish:error error:nil]; };
    if (start) [stream startCaptureWithCompletionHandler:done];
    else [stream stopCaptureWithCompletionHandler:done];
    return [reply wait:NULL];
}

void cue_finish(AVAssetWriter *writer) {
    CueReply *reply = [CueReply new];
    [writer finishWritingWithCompletionHandler:^{ [reply finish:nil error:nil]; }];
    [reply wait:NULL];
}

typedef struct {
    double time, x, y;
    uint64_t flags;
    uint16_t code;
    uint8_t kind, button;
} CueEvent;

@interface CueMonitor : NSObject {
@public
    BOOL held[128];
}
@property(nonatomic, strong) CueClock *clock;
@property(nonatomic, strong) NSMutableData *events;
@property(nonatomic) CFMachPortRef tap;
@property(nonatomic, strong) NSTimer *poll;
@property(nonatomic) BOOL keys;
@property(nonatomic) BOOL left;
@property(nonatomic) BOOL right;
@property(nonatomic) CGPoint last;
@property(nonatomic) double moved;
@end

@implementation CueMonitor
- (void)pointer:(CGPoint)p at:(double)t kind:(uint8_t)kind button:(uint8_t)b {
    if (!kind) {
        if (CGPointEqualToPoint(p, self.last) || t - self.moved < 0.008) return;
        self.moved = t;
    }
    self.last = p;
    CueEvent item = { t, p.x, p.y, 0, 0, kind, b };
    [self.events appendBytes:&item length:sizeof item];
}
- (void)key:(CGKeyCode)code down:(BOOL)down flags:(CGEventFlags)flags at:(double)t {
    if (!self.keys || code >= 128 || (code >= 54 && code <= 63) || held[code] == down) return;
    if (IsSecureEventInputEnabled()) { held[code] = NO; return; }
    held[code] = down;
    CueEvent item = { t, 0, 0, flags, code, down ? 3 : 4, 0 };
    [self.events appendBytes:&item length:sizeof item];
}
- (void)fallback {
    if (self.clock.paused) return;
    CGEventRef mouse = CGEventCreate(NULL);
    if (!mouse) return;
    CGPoint p = CGEventGetLocation(mouse);
    CFRelease(mouse);
    double t = NSProcessInfo.processInfo.systemUptime - self.clock.offset;
    BOOL left = CGEventSourceButtonState(kCGEventSourceStateCombinedSessionState, kCGMouseButtonLeft);
    BOOL right = CGEventSourceButtonState(kCGEventSourceStateCombinedSessionState, kCGMouseButtonRight);
    if (left != self.left) [self pointer:p at:t kind:left ? 1 : 2 button:0];
    if (right != self.right) [self pointer:p at:t kind:right ? 1 : 2 button:1];
    self.left = left;
    self.right = right;
    [self pointer:p at:t kind:0 button:0];
    if (self.keys && !IsSecureEventInputEnabled()) {
        CGEventFlags flags = CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState);
        for (CGKeyCode code = 0; code < 128; ++code) {
            BOOL down = CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, code);
            [self key:code down:down flags:flags at:t];
        }
    }
}
@end

static CGEventRef cue_tap(CGEventTapProxy proxy, CGEventType type, CGEventRef event, void *context) {
    CueMonitor *m = (__bridge CueMonitor *)context;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        CGEventTapEnable(m.tap, true);
    } else if (!m.clock.paused) {
        double t = NSProcessInfo.processInfo.systemUptime - m.clock.offset;
        if (type == kCGEventKeyDown || type == kCGEventKeyUp) {
            if (type == kCGEventKeyUp || !CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat)) {
                [m key:(CGKeyCode)CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode)
                   down:type == kCGEventKeyDown flags:CGEventGetFlags(event) at:t];
            }
        } else {
            BOOL down = type == kCGEventLeftMouseDown || type == kCGEventRightMouseDown;
            BOOL up = type == kCGEventLeftMouseUp || type == kCGEventRightMouseUp;
            [m pointer:CGEventGetLocation(event) at:t kind:down ? 1 : up ? 2 : 0
                 button:type == kCGEventRightMouseDown || type == kCGEventRightMouseUp];
        }
    }
    return event;
}

CueMonitor *cue_monitor(CueClock *clock, BOOL keys) {
    CueMonitor *m = [CueMonitor new];
    m.clock = clock;
    m.keys = keys;
    m.events = [NSMutableData data];
    m.last = CGPointMake(-1, -1);
    CGEventMask mask = CGEventMaskBit(kCGEventMouseMoved) | CGEventMaskBit(kCGEventLeftMouseDragged)
        | CGEventMaskBit(kCGEventRightMouseDragged) | CGEventMaskBit(kCGEventOtherMouseDragged)
        | CGEventMaskBit(kCGEventLeftMouseDown) | CGEventMaskBit(kCGEventLeftMouseUp)
        | CGEventMaskBit(kCGEventRightMouseDown) | CGEventMaskBit(kCGEventRightMouseUp);
    if (keys) mask |= CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventKeyUp);
    m.tap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionListenOnly,
        mask, cue_tap, (__bridge void *)m);
    if (m.tap) {
        CFRunLoopSourceRef src = CFMachPortCreateRunLoopSource(NULL, m.tap, 0);
        CFRunLoopAddSource(CFRunLoopGetMain(), src, kCFRunLoopCommonModes);
        CFRelease(src);
        CGEventTapEnable(m.tap, true);
    } else {
        m.poll = [NSTimer scheduledTimerWithTimeInterval:0.016 repeats:YES block:^(NSTimer *timer) { [m fallback]; }];
    }
    return m;
}

size_t cue_stop_monitor(CueMonitor *m) {
    if (m.tap) { CFMachPortInvalidate(m.tap); CFRelease(m.tap); m.tap = NULL; }
    [m.poll invalidate];
    m.poll = nil;
    return m.events.length / sizeof(CueEvent);
}

CueEvent cue_event(CueMonitor *m, size_t index) {
    return ((const CueEvent *)m.events.bytes)[index];
}

NSString *cue_label(CGKeyCode code) {
    TISInputSourceRef source = TISCopyCurrentKeyboardLayoutInputSource();
    if (!source) return nil;
    CFDataRef data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
    NSString *s = nil;
    if (data) {
        const UCKeyboardLayout *layout = (const UCKeyboardLayout *)CFDataGetBytePtr(data);
        UInt32 dead = 0;
        UniChar chars[4];
        UniCharCount len = 0;
        if (!UCKeyTranslate(layout, code, kUCKeyActionDisplay, 0, LMGetKbdType(),
            kUCKeyTranslateNoDeadKeysBit, &dead, 4, &len, chars) && len) {
            s = [NSString stringWithCharacters:chars length:len];
            if (![s stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length ||
                [s rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location != NSNotFound) s = nil;
        }
    }
    CFRelease(source);
    return s;
}
