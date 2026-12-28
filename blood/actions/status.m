#include "native.h"
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>

@interface CueStatusTarget : NSObject {
@public
    CueQueue queue;
    EventHandlerRef handler;
    EventHotKeyRef shortcuts[CUE_IDS];
    OSType signature;
    NSStatusItem *status;
    NSMenu *menu;
}
@end

@implementation CueStatusTarget
- (void)pick:(NSMenuItem *)sender {
    cue_push(&queue, (uint32_t)sender.tag);
}
@end

static CueStatusTarget *target(uint64_t handle) {
    return (__bridge CueStatusTarget *)(void *)(uintptr_t)handle;
}

static OSStatus pressed(EventHandlerCallRef next, EventRef event, void *data) {
    (void)next;
    CueStatusTarget *t = (__bridge CueStatusTarget *)data;
    EventHotKeyID hot;
    if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL, sizeof(hot), NULL, &hot)
        || hot.signature != t->signature || hot.id >= CUE_IDS || !t->shortcuts[hot.id]) return eventNotHandledErr;
    cue_push(&t->queue, hot.id);
    return noErr;
}

static OSType next_signature(void) {
    static OSType signature = 0x43756500;
    return ++signature;
}

uint64_t cue_actions_open(void) {
    if (!NSThread.isMainThread) return 0;
    @autoreleasepool {
        CueStatusTarget *t = [CueStatusTarget new];
        t->signature = next_signature();
        EventTypeSpec type = {kEventClassKeyboard, kEventHotKeyPressed};
        InstallApplicationEventHandler(pressed, 1, &type, (__bridge void *)t, &t->handler);
        t->status = [NSStatusBar.systemStatusBar statusItemWithLength:NSVariableStatusItemLength];
        NSImage *image = [NSImage imageWithSystemSymbolName:@"record.circle" accessibilityDescription:@"Cue"];
        if (image) {
            image.template = YES;
            t->status.button.image = image;
        } else {
            t->status.button.title = @"Cue";
        }
        return (uintptr_t)CFBridgingRetain(t);
    }
}

void cue_actions_clear(uint64_t handle) {
    CueStatusTarget *t = target(handle);
    for (unsigned i = 1; i < CUE_IDS; ++i) {
        if (t->shortcuts[i]) UnregisterEventHotKey(t->shortcuts[i]);
        t->shortcuts[i] = NULL;
    }
    t->signature = next_signature();
}

int32_t cue_actions_bind(uint64_t handle, uint32_t tag, uint32_t key, uint32_t mods) {
    CueStatusTarget *t = target(handle);
    if (!t->handler || !tag || tag >= CUE_IDS || t->shortcuts[tag]) return 0;
    EventHotKeyID hot = {t->signature, tag};
    return RegisterEventHotKey(key, mods, hot, GetApplicationEventTarget(), 0, &t->shortcuts[tag]) == noErr;
}

uint32_t cue_actions_poll(uint64_t handle) {
    return cue_pop(&target(handle)->queue);
}

void cue_actions_begin_menu(uint64_t handle) {
    CueStatusTarget *t = target(handle);
    t->menu = [NSMenu new];
    t->menu.autoenablesItems = NO;
}

void cue_actions_add(uint64_t handle, uint32_t tag, const char *label, const char *key, uint32_t flags, int32_t enabled) {
    @autoreleasepool {
        CueStatusTarget *t = target(handle);
        if (!tag) {
            [t->menu addItem:NSMenuItem.separatorItem];
            return;
        }
        NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:[NSString stringWithUTF8String:label]
            action:@selector(pick:) keyEquivalent:[NSString stringWithUTF8String:key]];
        item.tag = tag;
        item.keyEquivalentModifierMask = flags;
        item.target = t;
        item.enabled = enabled != 0;
        [t->menu addItem:item];
    }
}

void cue_actions_publish(uint64_t handle) {
    CueStatusTarget *t = target(handle);
    t->status.menu = t->menu;
}

int32_t cue_actions_visible(uint64_t handle) {
    return target(handle)->status.visible;
}

void cue_actions_close(uint64_t handle) {
    CueStatusTarget *t = CFBridgingRelease((void *)(uintptr_t)handle);
    cue_actions_clear(handle);
    if (t->handler) RemoveEventHandler(t->handler);
    if (t->status) [NSStatusBar.systemStatusBar removeStatusItem:t->status];
}

void cue_actions_dock(int32_t visible) {
    if (!NSThread.isMainThread) return;
    NSApplicationActivationPolicy policy = visible ? NSApplicationActivationPolicyRegular : NSApplicationActivationPolicyAccessory;
    if (NSApp.activationPolicy != policy && [NSApp setActivationPolicy:policy]) [NSApp activate];
}

int32_t cue_actions_about(void) {
    if (!NSThread.isMainThread || !NSApp) return 0;
    [NSApp activate];
    [NSApp orderFrontStandardAboutPanel:nil];
    return 1;
}
