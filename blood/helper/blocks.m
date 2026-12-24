#import <ScreenCaptureKit/ScreenCaptureKit.h>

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
