#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>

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

CueReply *cue_read(void) {
    CueReply *reply = pendingLine = [CueReply new];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        char *buf = NULL;
        size_t cap = 0;
        ssize_t n = getline(&buf, &cap, stdin);
        NSString *s = n < 0 ? nil : [[NSString alloc] initWithBytes:buf length:n encoding:NSUTF8StringEncoding];
        free(buf);
        [reply finish:s error:nil];
    });
    return reply;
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
