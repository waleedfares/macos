#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <dispatch/dispatch.h>
#include <stdbool.h>
#include <stdint.h>
#include <math.h>
#include <stdlib.h>

extern char *qs_solve(const uint8_t *pixels, size_t length, uint32_t width,
                      uint32_t height, bool *success);
extern void qs_free_result(char *result);

static NSString *const DisplayMode = @"DisplayMode";
static NSString *const AnswerColor = @"AnswerColor";
static NSString *const Opacity = @"Opacity";
static NSString *const SolveKey = @"SolveKey";
static NSString *const ToggleKey = @"ToggleKey";
static const NSInteger OpacityPresets[] = {20, 35, 50, 70, 85};
static const CGEventFlags KeyModifiers = kCGEventFlagMaskShift | kCGEventFlagMaskControl |
    kCGEventFlagMaskAlternate | kCGEventFlagMaskCommand;

typedef NS_ENUM(NSInteger, KeyCapture) {
    KeyCaptureNone,
    KeyCaptureSolve,
    KeyCaptureToggle,
};

static CGDirectDisplayID displayID(NSScreen *screen) {
    return [screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue];
}

static NSScreen *screenUnderCursor(void) {
    NSPoint cursor = NSEvent.mouseLocation;
    for (NSScreen *screen in NSScreen.screens) {
        if (NSMouseInRect(cursor, screen.frame, NO)) {
            return screen;
        }
    }
    return NSScreen.mainScreen;
}

static BOOL matchesKey(NSDictionary *binding, KeyCapture action, CGEventRef event) {
    CGEventFlags modifiers = CGEventGetFlags(event) & KeyModifiers;
    int64_t key = CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
    if (binding) {
        return key == [binding[@"key"] longLongValue] &&
            modifiers == [binding[@"modifiers"] unsignedLongLongValue];
    }
    NSEvent *keyEvent = [NSEvent eventWithCGEvent:event];
    if (action == KeyCaptureSolve) {
        return !(modifiers & (kCGEventFlagMaskCommand | kCGEventFlagMaskControl)) &&
            [keyEvent.characters isEqualToString:@"?"];
    }
    return modifiers == 0 &&
        [keyEvent.charactersIgnoringModifiers.uppercaseString isEqualToString:@"R"];
}

static NSDictionary *bindingForEvent(CGEventRef event) {
    CGEventFlags modifiers = CGEventGetFlags(event) & KeyModifiers;
    int64_t key = CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
    NSEvent *keyEvent = [NSEvent eventWithCGEvent:event];
    NSString *character = keyEvent.charactersIgnoringModifiers;
    NSString *name = nil;
    if (character.length == 1) {
        unichar first = [character characterAtIndex:0];
        if (first >= NSF1FunctionKey && first <= NSF35FunctionKey) {
            name = [NSString stringWithFormat:@"F%u", (unsigned)(first - NSF1FunctionKey + 1)];
        }
        switch (first) {
            case NSUpArrowFunctionKey: name = @"↑"; break;
            case NSDownArrowFunctionKey: name = @"↓"; break;
            case NSLeftArrowFunctionKey: name = @"←"; break;
            case NSRightArrowFunctionKey: name = @"→"; break;
            case ' ': name = @"Space"; break;
            case '\t': case NSBackTabCharacter: name = @"Tab"; break;
            case '\r': case NSEnterCharacter: name = @"Return"; break;
            case NSDeleteCharacter: case NSBackspaceCharacter: name = @"Delete"; break;
            case NSDeleteFunctionKey: name = @"Forward Delete"; break;
        }
    }
    if (!name) {
        NSCharacterSet *controls = NSCharacterSet.controlCharacterSet;
        name = character.length && [character rangeOfCharacterFromSet:controls].location == NSNotFound
            ? character.uppercaseString : [NSString stringWithFormat:@"Key %lld", (long long)key];
    }
    NSString *label = [NSString stringWithFormat:@"%@%@%@%@%@",
        modifiers & kCGEventFlagMaskControl ? @"⌃" : @"",
        modifiers & kCGEventFlagMaskAlternate ? @"⌥" : @"",
        modifiers & kCGEventFlagMaskShift ? @"⇧" : @"",
        modifiers & kCGEventFlagMaskCommand ? @"⌘" : @"", name];
    return @{@"key": @(key), @"modifiers": @(modifiers), @"label": label};
}

@interface AnswerView : NSView
@property(nonatomic, copy) NSAttributedString *answer;
@end

@implementation AnswerView
- (BOOL)isFlipped {
    return YES;
}

- (void)drawRect:(NSRect)dirtyRect {
    [NSGraphicsContext.currentContext setShouldAntialias:YES];
    [self.answer drawWithRect:NSInsetRect(self.bounds, 1, 1)
                      options:NSStringDrawingUsesLineFragmentOrigin |
                              NSStringDrawingUsesFontLeading |
                              NSStringDrawingTruncatesLastVisibleLine];
}
@end

@interface QuestionSolver : NSObject <NSApplicationDelegate, NSMenuDelegate>
- (CGEventRef)handleEvent:(CGEventRef)event type:(CGEventType)type;
@end

static CGEventRef keyboardCallback(CGEventTapProxy proxy, CGEventType type,
                                   CGEventRef event, void *context) {
    (void)proxy;
    @autoreleasepool {
        return [(__bridge QuestionSolver *)context handleEvent:event type:type];
    }
}

@implementation QuestionSolver {
    NSStatusItem *_statusItem;
    NSUserDefaults *_defaults;
    NSPanel *_panel;
    AnswerView *_answerView;
    NSTimer *_hideTimer;
    NSTimer *_permissionTimer;
    NSMutableIndexSet *_capturedKeys;
    CFMachPortRef _eventTap;
    CFRunLoopSourceRef _eventSource;
    KeyCapture _keyCapture;
    NSDictionary *_solveBinding;
    NSDictionary *_toggleBinding;
    BOOL _solving;
    NSString *_lastAnswer;
    CGDirectDisplayID _lastDisplay;
}

- (void)applicationDidFinishLaunching:(NSNotification *)notification {
    _defaults = NSUserDefaults.standardUserDefaults;
    [_defaults registerDefaults:@{DisplayMode: @"auto", AnswerColor: @"black", Opacity: @38}];
    _solveBinding = [_defaults dictionaryForKey:SolveKey];
    _toggleBinding = [_defaults dictionaryForKey:ToggleKey];
    _capturedKeys = [NSMutableIndexSet indexSet];

    _panel = [[NSPanel alloc] initWithContentRect:NSMakeRect(0, 0, 1, 1)
        styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
        backing:NSBackingStoreBuffered defer:NO];
    _panel.opaque = NO;
    _panel.backgroundColor = NSColor.clearColor;
    _panel.hasShadow = NO;
    _panel.hidesOnDeactivate = NO;
    _panel.ignoresMouseEvents = YES;
    _panel.animationBehavior = NSWindowAnimationBehaviorNone;
    _panel.level = NSScreenSaverWindowLevel;
    _panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
        NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorIgnoresCycle;
    _answerView = [[AnswerView alloc] initWithFrame:NSMakeRect(0, 0, 1, 1)];
    _panel.contentView = _answerView;

    _statusItem = [NSStatusBar.systemStatusBar statusItemWithLength:NSVariableStatusItemLength];
    _statusItem.menu = [[NSMenu alloc] initWithTitle:@"Question Solver"];
    _statusItem.menu.delegate = self;
    [self updateStatusButton];

    NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES};
    AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
    [self installEventTap];
    if (!_eventTap) {
        _permissionTimer = [NSTimer timerWithTimeInterval:2 repeats:YES block:^(NSTimer *timer) {
            [self installEventTap];
            if (self->_eventTap) {
                [timer invalidate];
                self->_permissionTimer = nil;
            }
        }];
        [NSRunLoop.mainRunLoop addTimer:_permissionTimer forMode:NSRunLoopCommonModes];
    }
}

- (void)applicationWillTerminate:(NSNotification *)notification {
    [_permissionTimer invalidate];
    [_hideTimer invalidate];
    if (_eventTap) {
        CFMachPortInvalidate(_eventTap);
        CFRunLoopRemoveSource(CFRunLoopGetMain(), _eventSource, kCFRunLoopCommonModes);
        CFRelease(_eventSource);
        CFRelease(_eventTap);
    }
}

- (void)installEventTap {
    if (_eventTap || !AXIsProcessTrusted()) {
        return;
    }
    CGEventMask mask = CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventKeyUp);
    _eventTap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionDefault,
        mask, keyboardCallback, (__bridge void *)self);
    if (!_eventTap) {
        return;
    }
    _eventSource = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, _eventTap, 0);
    if (!_eventSource) {
        CFMachPortInvalidate(_eventTap);
        CFRelease(_eventTap);
        _eventTap = NULL;
        return;
    }
    CFRunLoopAddSource(CFRunLoopGetMain(), _eventSource, kCFRunLoopCommonModes);
    CGEventTapEnable(_eventTap, true);
}

- (CGEventRef)handleEvent:(CGEventRef)event type:(CGEventType)type {
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        [_capturedKeys removeAllIndexes];
        CGEventTapEnable(_eventTap, true);
        return event;
    }

    NSUInteger key = (NSUInteger)CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
    if ([_capturedKeys containsIndex:key]) {
        if (type == kCGEventKeyUp) {
            [_capturedKeys removeIndex:key];
        }
        return NULL;
    }
    if (type != kCGEventKeyDown ||
        CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat)) {
        return event;
    }

    if (_keyCapture != KeyCaptureNone) {
        [_capturedKeys addIndex:key];
        if (key != 53) { // Escape cancels on every keyboard layout.
            KeyCapture other = _keyCapture == KeyCaptureSolve ? KeyCaptureToggle : KeyCaptureSolve;
            NSDictionary *otherBinding = other == KeyCaptureSolve ? _solveBinding : _toggleBinding;
            if (!matchesKey(otherBinding, other, event)) {
                NSDictionary *binding = bindingForEvent(event);
                if (_keyCapture == KeyCaptureSolve) {
                    _solveBinding = binding;
                    [_defaults setObject:binding forKey:SolveKey];
                } else {
                    _toggleBinding = binding;
                    [_defaults setObject:binding forKey:ToggleKey];
                }
            }
        }
        _keyCapture = KeyCaptureNone;
        [self updateStatusButton];
        return NULL;
    }

    if (matchesKey(_solveBinding, KeyCaptureSolve, event)) {
        dispatch_async(dispatch_get_main_queue(), ^{ [self solve:nil]; });
    } else if (matchesKey(_toggleBinding, KeyCaptureToggle, event)) {
        dispatch_async(dispatch_get_main_queue(), ^{ [self toggle:nil]; });
    }
    return event;
}

- (void)updateStatusButton {
    NSStatusBarButton *button = _statusItem.button;
    if (_keyCapture != KeyCaptureNone) {
        button.image = nil;
        button.title = @"Press key…";
        button.toolTip = @"Press the new key or Esc to cancel";
    } else {
        button.image = [NSImage imageWithSystemSymbolName:@"questionmark.circle"
                                  accessibilityDescription:@"Question Solver"];
        button.title = @"";
        button.toolTip = @"Question Solver";
    }
}

- (NSMenuItem *)addItem:(NSString *)title action:(SEL)action toMenu:(NSMenu *)menu {
    NSMenuItem *item = [menu addItemWithTitle:title action:action keyEquivalent:@""];
    item.target = self;
    return item;
}

- (NSMenu *)addSubmenu:(NSString *)title toMenu:(NSMenu *)menu {
    NSMenuItem *item = [self addItem:title action:NULL toMenu:menu];
    item.submenu = [[NSMenu alloc] initWithTitle:title];
    return item.submenu;
}

- (void)addChoices:(NSArray<NSString *> *)titles values:(NSArray *)values
               key:(NSString *)key selected:(id)selected toMenu:(NSMenu *)menu {
    for (NSUInteger index = 0; index < titles.count; index++) {
        id value = values[index];
        NSMenuItem *item = [self addItem:titles[index] action:@selector(selectSetting:) toMenu:menu];
        item.representedObject = @{@"key": key, @"value": value};
        item.state = [value isEqual:selected] ? NSControlStateValueOn : NSControlStateValueOff;
    }
}

- (void)menuNeedsUpdate:(NSMenu *)menu {
    [menu removeAllItems];
    NSString *solve = _solveBinding[@"label"] ?: @"?";
    NSString *toggle = _toggleBinding[@"label"] ?: @"R";
    [self addItem:[NSString stringWithFormat:@"Solve Screen (%@)", solve]
           action:@selector(solve:) toMenu:menu];
    [self addItem:[NSString stringWithFormat:@"Toggle Answer (%@)", toggle]
           action:@selector(toggle:) toMenu:menu];
    [menu addItem:NSMenuItem.separatorItem];

    NSMenu *mode = [self addSubmenu:@"Display Mode" toMenu:menu];
    [self addChoices:@[@"Auto-show (bottom-left)", @"Hidden until toggle pressed"]
              values:@[@"auto", @"reveal"] key:DisplayMode
            selected:[_defaults stringForKey:DisplayMode] toMenu:mode];

    NSMenu *color = [self addSubmenu:@"Answer Color" toMenu:menu];
    [self addChoices:@[@"Black", @"White"] values:@[@"black", @"white"] key:AnswerColor
            selected:[_defaults stringForKey:AnswerColor] toMenu:color];

    NSMenu *opacity = [self addSubmenu:@"Opacity" toMenu:menu];
    NSMutableArray *titles = [NSMutableArray array];
    NSMutableArray *values = [NSMutableArray array];
    NSInteger current = [_defaults integerForKey:Opacity];
    NSInteger selected = OpacityPresets[0];
    for (NSUInteger index = 0; index < sizeof(OpacityPresets) / sizeof(OpacityPresets[0]); index++) {
        NSInteger preset = OpacityPresets[index];
        [titles addObject:[NSString stringWithFormat:@"%ld%%", (long)preset]];
        [values addObject:@(preset)];
        if (labs(preset - current) < labs(selected - current)) {
            selected = preset;
        }
    }
    [self addChoices:titles values:values key:Opacity selected:@(selected) toMenu:opacity];

    NSMenu *keybinds = [self addSubmenu:@"Keybinds" toMenu:menu];
    NSMenuItem *setSolve = [self addItem:_keyCapture == KeyCaptureSolve
        ? @"Press new Solve key… (Esc cancels)" : [NSString stringWithFormat:@"Set Solve Key (%@)", solve]
        action:@selector(captureKey:) toMenu:keybinds];
    setSolve.tag = KeyCaptureSolve;
    NSMenuItem *setToggle = [self addItem:_keyCapture == KeyCaptureToggle
        ? @"Press new Toggle key… (Esc cancels)" : [NSString stringWithFormat:@"Set Toggle Key (%@)", toggle]
        action:@selector(captureKey:) toMenu:keybinds];
    setToggle.tag = KeyCaptureToggle;
    [keybinds addItem:NSMenuItem.separatorItem];
    [self addItem:@"Reset Defaults (?, R)" action:@selector(resetKeys:) toMenu:keybinds];
    [menu addItem:NSMenuItem.separatorItem];
    [self addItem:@"Quit" action:@selector(quit:) toMenu:menu];
}

- (void)selectSetting:(NSMenuItem *)item {
    NSString *key = item.representedObject[@"key"];
    id value = item.representedObject[@"value"];
    [_defaults setObject:value forKey:key];
    if (_panel.visible) {
        if ([key isEqualToString:DisplayMode] && [value isEqualToString:@"reveal"]) {
            [self hideAnswer];
        } else {
            [self updateAnswer];
        }
    }
}

- (void)captureKey:(NSMenuItem *)item {
    [self installEventTap];
    if (!_eventTap) {
        NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES};
        AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
        return;
    }
    _keyCapture = item.tag;
    [self updateStatusButton];
}

- (void)resetKeys:(NSMenuItem *)item {
    [_defaults removeObjectForKey:SolveKey];
    [_defaults removeObjectForKey:ToggleKey];
    _solveBinding = nil;
    _toggleBinding = nil;
    _keyCapture = KeyCaptureNone;
    [self updateStatusButton];
}

- (void)quit:(NSMenuItem *)item {
    [NSApp terminate:nil];
}

- (void)solve:(NSMenuItem *)item {
    if (_solving) {
        return;
    }
    [self hideAnswer];
    if (!CGPreflightScreenCaptureAccess()) {
        CGRequestScreenCaptureAccess();
        return;
    }
    CGDirectDisplayID target = displayID(screenUnderCursor()) ?: CGMainDisplayID();
    _solving = YES;

    [SCShareableContent getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:YES
        completionHandler:^(SCShareableContent *content, NSError *error) {
            if (error) {
                [self finishSolve:@"Capture failed" success:NO display:target];
                return;
            }
            SCDisplay *chosen = nil;
            for (SCDisplay *display in content.displays) {
                if (display.displayID == target) {
                    chosen = display;
                    break;
                }
            }
            if (!chosen) {
                [self finishSolve:@"Capture failed" success:NO display:target];
                return;
            }
            NSMutableArray<SCRunningApplication *> *excluded = [NSMutableArray array];
            int pid = NSProcessInfo.processInfo.processIdentifier;
            for (SCRunningApplication *application in content.applications) {
                if (application.processID == pid) {
                    [excluded addObject:application];
                }
            }
            SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:chosen
                excludingApplications:excluded exceptingWindows:@[]];
            SCStreamConfiguration *configuration = [[SCStreamConfiguration alloc] init];
            configuration.width = (size_t)llround(filter.contentRect.size.width * filter.pointPixelScale);
            configuration.height = (size_t)llround(filter.contentRect.size.height * filter.pointPixelScale);
            configuration.showsCursor = NO;
            [SCScreenshotManager captureImageWithFilter:filter configuration:configuration
                completionHandler:^(CGImageRef image, NSError *captureError) {
                    if (!image || captureError) {
                        [self finishSolve:@"Capture failed" success:NO display:target];
                        return;
                    }
                    CGImageRetain(image);
                    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
                        @autoreleasepool {
                            [self solveImage:image display:target];
                            CGImageRelease(image);
                        }
                    });
                }];
        }];
}

- (void)solveImage:(CGImageRef)image display:(CGDirectDisplayID)display {
    size_t width = CGImageGetWidth(image);
    size_t height = CGImageGetHeight(image);
    if (!width || !height || width > UINT32_MAX || height > UINT32_MAX ||
        width > SIZE_MAX / 4 / height) {
        [self finishSolve:@"Capture failed" success:NO display:display];
        return;
    }
    NSMutableData *pixels = [NSMutableData dataWithLength:width * height * 4];
    CGColorSpaceRef colorSpace = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef bitmap = CGBitmapContextCreate(pixels.mutableBytes, width, height, 8, width * 4,
        colorSpace, kCGImageAlphaNoneSkipLast | kCGBitmapByteOrder32Big);
    CGColorSpaceRelease(colorSpace);
    if (!bitmap) {
        [self finishSolve:@"Capture failed" success:NO display:display];
        return;
    }
    CGContextDrawImage(bitmap, CGRectMake(0, 0, width, height), image);
    CGContextRelease(bitmap);

    bool success = false;
    char *result = qs_solve(pixels.bytes, pixels.length, (uint32_t)width, (uint32_t)height, &success);
    NSString *answer = [NSString stringWithUTF8String:result];
    qs_free_result(result);
    [self finishSolve:answer ?: @"Invalid response" success:success && answer != nil display:display];
}

- (void)finishSolve:(NSString *)answer success:(BOOL)success display:(CGDirectDisplayID)display {
    dispatch_async(dispatch_get_main_queue(), ^{
        self->_solving = NO;
        self->_lastAnswer = answer;
        self->_lastDisplay = display;
        if (success) {
            NSPasteboard *pasteboard = NSPasteboard.generalPasteboard;
            [pasteboard clearContents];
            [pasteboard setString:answer forType:NSPasteboardTypeString];
        }
        if ([[self->_defaults stringForKey:DisplayMode] isEqualToString:@"auto"]) {
            [self showAnswer];
        } else {
            [self hideAnswer];
        }
    });
}

- (void)toggle:(NSMenuItem *)item {
    if (_panel.visible) {
        [self hideAnswer];
    } else if (_lastAnswer.length) {
        [self showAnswer];
    }
}

- (void)updateAnswer {
    NSScreen *screen = screenUnderCursor();
    for (NSScreen *candidate in NSScreen.screens) {
        if (displayID(candidate) == _lastDisplay) {
            screen = candidate;
            break;
        }
    }
    NSRect visible = screen.visibleFrame;
    NSColor *color = [[_defaults stringForKey:AnswerColor] isEqualToString:@"white"]
        ? NSColor.whiteColor : NSColor.blackColor;
    NSAttributedString *answer = [[NSAttributedString alloc] initWithString:_lastAnswer
        attributes:@{NSFontAttributeName: [NSFont systemFontOfSize:18 weight:NSFontWeightSemibold],
                     NSForegroundColorAttributeName: color}];
    CGFloat width = MAX(1, MIN(720, NSWidth(visible) - 24));
    CGFloat height = MAX(1, NSHeight(visible) - 24);
    NSRect bounds = [answer boundingRectWithSize:NSMakeSize(width, height)
        options:NSStringDrawingUsesLineFragmentOrigin | NSStringDrawingUsesFontLeading];
    NSRect frame = NSMakeRect(NSMinX(visible) + 10, NSMinY(visible) + 10,
        MIN(width + 2, ceil(NSWidth(bounds)) + 4), MIN(height + 2, ceil(NSHeight(bounds)) + 4));
    [_panel setFrame:frame display:NO];
    _panel.alphaValue = [_defaults integerForKey:Opacity] / 100.0;
    _answerView.answer = answer;
    _answerView.needsDisplay = YES;
}

- (void)showAnswer {
    [self updateAnswer];
    [_panel orderFrontRegardless];
    [_hideTimer invalidate];
    _hideTimer = [NSTimer timerWithTimeInterval:2.5 repeats:NO block:^(NSTimer *timer) {
        if (timer == self->_hideTimer) {
            [self hideAnswer];
        }
    }];
    [NSRunLoop.mainRunLoop addTimer:_hideTimer forMode:NSRunLoopCommonModes];
}

- (void)hideAnswer {
    [_hideTimer invalidate];
    _hideTimer = nil;
    [_panel orderOut:nil];
}
@end

void qs_run_app(void) {
    @autoreleasepool {
        NSApplication *app = NSApplication.sharedApplication;
        [app setActivationPolicy:NSApplicationActivationPolicyAccessory];
        __attribute__((objc_precise_lifetime)) QuestionSolver *delegate = [[QuestionSolver alloc] init];
        app.delegate = delegate;
        [app run];
    }
}
