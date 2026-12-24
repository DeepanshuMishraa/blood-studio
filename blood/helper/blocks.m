#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#import <WebKit/WebKit.h>
#import <Speech/Speech.h>

#define CUE_INFO "<plist version=\"1.0\"><dict>" \
    "<key>CFBundleName</key><string>Blood Studio</string>" \
    "<key>NSCameraUsageDescription</key><string>Capture your chosen camera or connected iPhone screen.</string>" \
    "<key>NSMicrophoneUsageDescription</key><string>Record the selected microphone or follow your voice in the teleprompter.</string>" \
    "<key>NSSpeechRecognitionUsageDescription</key><string>Recognize speech on this Mac for captions and the teleprompter.</string>" \
    "</dict></plist>"
__attribute__((used, section("__TEXT,__info_plist")))
static const char cue_info[sizeof(CUE_INFO) - 1] = CUE_INFO;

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

BOOL cue_allow_video(void) {
    CueReply *reply = [CueReply new];
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL granted) {
        [reply finish:@(granted) error:nil];
    }];
    return [[reply wait:NULL] boolValue];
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
@property(nonatomic) BOOL previewWhilePaused;
@property(atomic, strong) SFSpeechAudioBufferRecognitionRequest *request;
@end

@implementation CueOutput
- (void)submit:(CMSampleBufferRef)sample kind:(NSInteger)kind {
    if (!CMSampleBufferIsValid(sample)) return;
    @autoreleasepool {
        double offset;
        @synchronized (self.clock) {
            if (self.clock.paused && !self.previewWhilePaused) return;
            offset = self.clock.paused ? -1 : self.clock.offset;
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
NSData *cue_inspect(CueOutput *sink) {
    __block NSData *snapshot;
    dispatch_sync(sink.queue, ^{ snapshot = [sink.storage copy]; });
    return snapshot;
}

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

typedef uint8_t (*PreviewHandler)(CVPixelBufferRef, void *, void *, int32_t, uint32_t);

@interface CuePreview : NSObject
@property(nonatomic, strong) dispatch_queue_t queue;
@property(nonatomic, strong) dispatch_semaphore_t free;
@property(nonatomic, strong) id context;
@property(nonatomic, strong) NSMutableData *buffer;
@property(nonatomic) PreviewHandler render;
@property(nonatomic) int32_t fd;
@property(nonatomic) uint32_t side;
@end
@implementation CuePreview
@end

CuePreview *cue_preview(PreviewHandler render, id context, NSMutableData *buffer, int32_t fd, uint32_t side) {
    signal(SIGPIPE, SIG_IGN);
    CuePreview *pump = [CuePreview new];
    pump.queue = dispatch_queue_create("studio.preview", dispatch_queue_attr_make_with_qos_class(
        DISPATCH_QUEUE_SERIAL, QOS_CLASS_UTILITY, 0));
    pump.free = dispatch_semaphore_create(1);
    pump.context = context;
    pump.buffer = buffer;
    pump.render = render;
    pump.fd = fd;
    pump.side = side;
    return pump;
}

BOOL cue_preview_submit(CuePreview *pump, CVPixelBufferRef pixel) {
    if (dispatch_semaphore_wait(pump.free, DISPATCH_TIME_NOW)) return NO;
    CVPixelBufferRetain(pixel);
    dispatch_async(pump.queue, ^{
        @autoreleasepool {
            if (pump.render(pixel, (__bridge void *)pump.context, pump.buffer.mutableBytes, pump.fd, pump.side))
                dispatch_semaphore_signal(pump.free);
            CVPixelBufferRelease(pixel);
        }
    });
    return YES;
}

void cue_preview_drain(CuePreview *pump) { dispatch_sync(pump.queue, ^{}); }

@interface CueNavigation : CueReply <WKNavigationDelegate>
@end
@implementation CueNavigation
- (void)webView:(WKWebView *)web didFinishNavigation:(WKNavigation *)navigation {
    [self finish:@YES error:nil];
}
- (void)webView:(WKWebView *)web didFailNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    [self finish:nil error:error];
}
- (void)webView:(WKWebView *)web didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    [self finish:nil error:error];
}
@end

CueReply *cue_navigate(WKWebView *web, NSURL *url) {
    CueNavigation *navigation = [CueNavigation new];
    web.navigationDelegate = navigation;
    [web loadRequest:[NSURLRequest requestWithURL:url]];
    return navigation;
}

CueReply *cue_js(WKWebView *web, NSString *script, NSDictionary *args) {
    CueReply *reply = [CueReply new];
    [web callAsyncJavaScript:script arguments:args inFrame:nil inContentWorld:WKContentWorld.pageWorld
        completionHandler:^(id result, NSError *error) { [reply finish:result error:error]; }];
    return reply;
}

CueReply *cue_snapshot(WKWebView *web, WKSnapshotConfiguration *config) {
    CueReply *reply = [CueReply new];
    [web takeSnapshotWithConfiguration:config completionHandler:^(NSImage *image, NSError *error) {
        [reply finish:image error:error];
    }];
    return reply;
}

NSInteger cue_speech_authorization(void) {
    CueReply *reply = [CueReply new];
    [SFSpeechRecognizer requestAuthorization:^(SFSpeechRecognizerAuthorizationStatus status) {
        [reply finish:@(status) error:nil];
    }];
    return [[reply wait:NULL] integerValue];
}

CueReply *cue_reply(void) { return [CueReply new]; }

SFSpeechRecognitionTask *cue_recognize(SFSpeechRecognizer *recognizer, SFSpeechRecognitionRequest *request, CueReply *reply) {
    return [recognizer recognitionTaskWithRequest:request resultHandler:^(SFSpeechRecognitionResult *result, NSError *error) {
        [reply finish:result error:error];
    }];
}
