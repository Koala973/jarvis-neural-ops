#import <Cocoa/Cocoa.h>
#import <WebKit/WebKit.h>
#include <signal.h>

static void jarvis_activate_app(void) {
    if (@available(macOS 14.0, *)) {
        [NSApp activate];
    } else {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
        [NSApp activateIgnoringOtherApps:YES];
#pragma clang diagnostic pop
    }
}

@interface JarvisAppDelegate : NSObject <NSApplicationDelegate, NSWindowDelegate, WKNavigationDelegate, WKUIDelegate>
@property (nonatomic, copy) NSString *bootURL;
@property (nonatomic, copy) NSString *allowedHost;
@property (nonatomic, strong) NSNumber *allowedPort;
@property (nonatomic, strong) NSWindow *window;
@property (nonatomic, strong) WKWebView *webView;
@property (nonatomic, strong) NSStatusItem *statusItem;
@property (nonatomic, assign) BOOL retriedLoad;
@property (nonatomic, assign) BOOL terminating;
@property (nonatomic, assign) void (*onTerminate)(void);
@property (nonatomic, strong) dispatch_source_t sigTermSource;
@property (nonatomic, strong) dispatch_source_t sigIntSource;
@end

@implementation JarvisAppDelegate

- (BOOL)isAllowedLoopbackURL:(NSURL *)url {
    if (!url) return NO;
    NSString *scheme = url.scheme.lowercaseString;
    if ([scheme isEqualToString:@"about"]) return YES;
    if (![scheme isEqualToString:@"http"]) return NO;
    NSString *host = url.host.lowercaseString;
    if (!([host isEqualToString:@"127.0.0.1"] || [host isEqualToString:@"localhost"])) {
        return NO;
    }
    if (self.allowedPort && url.port && ![url.port isEqualToNumber:self.allowedPort]) {
        return NO;
    }
    return YES;
}

- (void)buildMainMenu {
    NSMenu *mainMenu = [[NSMenu alloc] initWithTitle:@""];

    // App menu
    NSMenuItem *appMenuItem = [[NSMenuItem alloc] init];
    NSMenu *appMenu = [[NSMenu alloc] initWithTitle:@"Jarvis"];
    [appMenu addItemWithTitle:@"关于 JARVIS Neural Ops"
                       action:@selector(orderFrontStandardAboutPanel:)
                keyEquivalent:@""];
    [appMenu addItem:[NSMenuItem separatorItem]];
    [appMenu addItemWithTitle:@"隐藏 JARVIS"
                       action:@selector(hide:)
                keyEquivalent:@"h"];
    NSMenuItem *hideOthers = [appMenu addItemWithTitle:@"隐藏其他"
                                                action:@selector(hideOtherApplications:)
                                         keyEquivalent:@"h"];
    hideOthers.keyEquivalentModifierMask = NSEventModifierFlagOption | NSEventModifierFlagCommand;
    [appMenu addItemWithTitle:@"全部显示"
                       action:@selector(unhideAllApplications:)
                keyEquivalent:@""];
    [appMenu addItem:[NSMenuItem separatorItem]];
    [appMenu addItemWithTitle:@"退出 JARVIS"
                       action:@selector(terminate:)
                keyEquivalent:@"q"];
    appMenuItem.submenu = appMenu;
    [mainMenu addItem:appMenuItem];

    // Edit menu (essential so Cmd+C / Cmd+V / Cmd+A / Cmd+Z work inside WKWebView inputs)
    NSMenuItem *editMenuItem = [[NSMenuItem alloc] init];
    NSMenu *editMenu = [[NSMenu alloc] initWithTitle:@"编辑"];
    [editMenu addItemWithTitle:@"撤销" action:@selector(undo:) keyEquivalent:@"z"];
    NSMenuItem *redoItem = [editMenu addItemWithTitle:@"重做" action:@selector(redo:) keyEquivalent:@"Z"];
    redoItem.keyEquivalentModifierMask = NSEventModifierFlagShift | NSEventModifierFlagCommand;
    [editMenu addItem:[NSMenuItem separatorItem]];
    [editMenu addItemWithTitle:@"剪切" action:@selector(cut:) keyEquivalent:@"x"];
    [editMenu addItemWithTitle:@"复制" action:@selector(copy:) keyEquivalent:@"c"];
    [editMenu addItemWithTitle:@"粘贴" action:@selector(paste:) keyEquivalent:@"v"];
    [editMenu addItemWithTitle:@"全选" action:@selector(selectAll:) keyEquivalent:@"a"];
    editMenuItem.submenu = editMenu;
    [mainMenu addItem:editMenuItem];

    // View menu
    NSMenuItem *viewMenuItem = [[NSMenuItem alloc] init];
    NSMenu *viewMenu = [[NSMenu alloc] initWithTitle:@"视图"];
    NSMenuItem *reloadItem = [viewMenu addItemWithTitle:@"重新加载驾驶舱"
                                                 action:@selector(reloadCockpit:)
                                          keyEquivalent:@"r"];
    reloadItem.target = self;
    NSMenuItem *fsItem = [viewMenu addItemWithTitle:@"进入/退出全屏"
                                             action:@selector(toggleFullScreen:)
                                      keyEquivalent:@"f"];
    fsItem.keyEquivalentModifierMask = NSEventModifierFlagControl | NSEventModifierFlagCommand;
    viewMenuItem.submenu = viewMenu;
    [mainMenu addItem:viewMenuItem];

    // Window menu
    NSMenuItem *windowMenuItem = [[NSMenuItem alloc] init];
    NSMenu *windowMenu = [[NSMenu alloc] initWithTitle:@"窗口"];
    [windowMenu addItemWithTitle:@"关闭窗口" action:@selector(performClose:) keyEquivalent:@"w"];
    [windowMenu addItemWithTitle:@"最小化" action:@selector(performMiniaturize:) keyEquivalent:@"m"];
    [windowMenu addItemWithTitle:@"缩放" action:@selector(performZoom:) keyEquivalent:@""];
    windowMenuItem.submenu = windowMenu;
    [mainMenu addItem:windowMenuItem];

    [NSApp setMainMenu:mainMenu];
    [NSApp setWindowsMenu:windowMenu];
}

- (void)setupStatusItem {
    self.statusItem = [[NSStatusBar systemStatusBar] statusItemWithLength:NSVariableStatusItemLength];
    if (self.statusItem.button) {
        NSImage *icon = [NSImage imageNamed:NSImageNameApplicationIcon];
        if (icon) {
            NSImage *small = [icon copy];
            small.size = NSMakeSize(18.0, 18.0);
            self.statusItem.button.image = small;
            self.statusItem.button.imageScaling = NSImageScaleProportionallyDown;
        } else {
            self.statusItem.button.title = @"J";
        }
        self.statusItem.button.toolTip = @"JARVIS // NEURAL OPS";
    }

    NSMenu *menu = [[NSMenu alloc] initWithTitle:@"JARVIS"];
    NSMenuItem *openItem = [[NSMenuItem alloc] initWithTitle:@"打开 JARVIS 驾驶舱"
                                                      action:@selector(showMainWindow:)
                                               keyEquivalent:@""];
    openItem.target = self;
    [menu addItem:openItem];

    NSMenuItem *reloadItem = [[NSMenuItem alloc] initWithTitle:@"重新加载界面"
                                                        action:@selector(reloadCockpit:)
                                                 keyEquivalent:@""];
    reloadItem.target = self;
    [menu addItem:reloadItem];

    [menu addItem:[NSMenuItem separatorItem]];

    NSMenuItem *quitItem = [[NSMenuItem alloc] initWithTitle:@"退出 JARVIS"
                                                      action:@selector(quitApp:)
                                               keyEquivalent:@"q"];
    quitItem.target = self;
    [menu addItem:quitItem];

    self.statusItem.menu = menu;
}

- (void)showMainWindow:(id)sender {
    (void)sender;
    if (!self.window) return;
    if ([self.window isMiniaturized]) {
        [self.window deminiaturize:nil];
    }
    [self.window makeKeyAndOrderFront:nil];
    jarvis_activate_app();
}

- (void)reloadCockpit:(id)sender {
    (void)sender;
    if (!self.webView) return;
    if (self.webView.URL) {
        [self.webView reload];
    } else if (self.bootURL.length > 0) {
        NSURL *url = [NSURL URLWithString:self.bootURL];
        if (url) {
            [self.webView loadRequest:[NSURLRequest requestWithURL:url]];
        }
    }
}

- (void)quitApp:(id)sender {
    (void)sender;
    self.terminating = YES;
    [NSApp terminate:nil];
}

- (void)installSignalHandlers {
    signal(SIGTERM, SIG_IGN);
    signal(SIGINT, SIG_IGN);

    __weak typeof(self) weakSelf = self;
    self.sigTermSource = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGTERM, 0, dispatch_get_main_queue());
    if (self.sigTermSource) {
        dispatch_source_set_event_handler(self.sigTermSource, ^{
            __strong typeof(weakSelf) strongSelf = weakSelf;
            if (strongSelf) {
                strongSelf.terminating = YES;
            }
            [NSApp terminate:nil];
        });
        dispatch_resume(self.sigTermSource);
    }

    self.sigIntSource = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGINT, 0, dispatch_get_main_queue());
    if (self.sigIntSource) {
        dispatch_source_set_event_handler(self.sigIntSource, ^{
            __strong typeof(weakSelf) strongSelf = weakSelf;
            if (strongSelf) {
                strongSelf.terminating = YES;
            }
            [NSApp terminate:nil];
        });
        dispatch_resume(self.sigIntSource);
    }
}

- (void)applicationDidFinishLaunching:(NSNotification *)notification {
    (void)notification;
    [self installSignalHandlers];
    [self buildMainMenu];
    [self setupStatusItem];

    NSScreen *screen = [NSScreen mainScreen];
    NSRect visible = screen ? screen.visibleFrame : NSMakeRect(0, 0, 1440, 900);
    CGFloat width = MIN(1380.0, MAX(980.0, visible.size.width * 0.90));
    CGFloat height = MIN(880.0, MAX(680.0, visible.size.height * 0.90));
    CGFloat originX = visible.origin.x + (visible.size.width - width) * 0.5;
    CGFloat originY = visible.origin.y + (visible.size.height - height) * 0.5;

    NSWindowStyleMask style =
        NSWindowStyleMaskTitled |
        NSWindowStyleMaskClosable |
        NSWindowStyleMaskMiniaturizable |
        NSWindowStyleMaskResizable;

    self.window = [[NSWindow alloc] initWithContentRect:NSMakeRect(originX, originY, width, height)
                                              styleMask:style
                                                backing:NSBackingStoreBuffered
                                                  defer:NO];
    self.window.title = @"JARVIS // NEURAL OPS";
    self.window.minSize = NSMakeSize(960.0, 640.0);
    self.window.backgroundColor = [NSColor colorWithRed:0.0 green:0.0 blue:0.0 alpha:1.0];
    self.window.delegate = self;
    self.window.releasedWhenClosed = NO;
    [self.window setFrameAutosaveName:@"JarvisMainWindowV1"];

    WKWebViewConfiguration *config = [[WKWebViewConfiguration alloc] init];
    config.websiteDataStore = [WKWebsiteDataStore defaultDataStore];
    config.preferences.javaScriptCanOpenWindowsAutomatically = NO;

    self.webView = [[WKWebView alloc] initWithFrame:self.window.contentView.bounds configuration:config];
    self.webView.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    self.webView.navigationDelegate = self;
    self.webView.UIDelegate = self;
    [self.webView setValue:@NO forKey:@"drawsBackground"];

    [self.window.contentView addSubview:self.webView];

    NSURL *url = [NSURL URLWithString:self.bootURL];
    if (url) {
        [self.webView loadRequest:[NSURLRequest requestWithURL:url]];
    }

    [self.window makeKeyAndOrderFront:nil];
    jarvis_activate_app();
}

- (BOOL)windowShouldClose:(NSWindow *)sender {
    if (self.terminating) {
        return YES;
    }
    // Keep the live WKWebView & daemon session ready in the Menu Bar / Dock so reopening is instant.
    [sender orderOut:nil];
    return NO;
}

- (BOOL)applicationShouldHandleReopen:(NSApplication *)sender hasVisibleWindows:(BOOL)flag {
    (void)sender;
    if (!flag) {
        [self showMainWindow:nil];
    }
    return YES;
}

- (BOOL)applicationShouldTerminateAfterLastWindowClosed:(NSApplication *)sender {
    (void)sender;
    return NO;
}

- (void)applicationWillTerminate:(NSNotification *)notification {
    (void)notification;
    self.terminating = YES;
    if (self.statusItem) {
        [[NSStatusBar systemStatusBar] removeStatusItem:self.statusItem];
        self.statusItem = nil;
    }
    if (self.onTerminate) {
        void (*cb)(void) = self.onTerminate;
        self.onTerminate = NULL;
        cb();
    }
}

#pragma mark - WKNavigationDelegate

- (void)webView:(WKWebView *)webView
    decidePolicyForNavigationAction:(WKNavigationAction *)navigationAction
                    decisionHandler:(void (^)(WKNavigationActionPolicy))decisionHandler {
    (void)webView;
    NSURL *url = navigationAction.request.URL;
    if ([self isAllowedLoopbackURL:url]) {
        decisionHandler(WKNavigationActionPolicyAllow);
        return;
    }
    if (navigationAction.targetFrame == nil || navigationAction.targetFrame.isMainFrame) {
        if (url && ([url.scheme.lowercaseString isEqualToString:@"http"] ||
                    [url.scheme.lowercaseString isEqualToString:@"https"])) {
            [[NSWorkspace sharedWorkspace] openURL:url];
        }
        decisionHandler(WKNavigationActionPolicyCancel);
        return;
    }
    decisionHandler(WKNavigationActionPolicyCancel);
}

- (void)webView:(WKWebView *)webView
    didFailProvisionalNavigation:(WKNavigation *)navigation
                       withError:(NSError *)error {
    (void)navigation;
    if (error.code == NSURLErrorCancelled) return;
    if (!self.retriedLoad && self.bootURL.length > 0) {
        self.retriedLoad = YES;
        NSURL *url = [NSURL URLWithString:self.bootURL];
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(400 * NSEC_PER_MSEC)),
                       dispatch_get_main_queue(), ^{
            if (url) {
                [webView loadRequest:[NSURLRequest requestWithURL:url]];
            }
        });
    }
}

#pragma mark - WKUIDelegate

- (WKWebView *)webView:(WKWebView *)webView
    createWebViewWithConfiguration:(WKWebViewConfiguration *)configuration
               forNavigationAction:(WKNavigationAction *)navigationAction
                    windowFeatures:(WKWindowFeatures *)windowFeatures {
    (void)webView;
    (void)configuration;
    (void)windowFeatures;
    NSURL *url = navigationAction.request.URL;
    if (url && ([url.scheme.lowercaseString isEqualToString:@"http"] ||
                [url.scheme.lowercaseString isEqualToString:@"https"])) {
        if (![self isAllowedLoopbackURL:url]) {
            [[NSWorkspace sharedWorkspace] openURL:url];
        }
    }
    return nil;
}

- (void)webView:(WKWebView *)webView
    runJavaScriptAlertPanelWithMessage:(NSString *)message
                      initiatedByFrame:(WKFrameInfo *)frame
                     completionHandler:(void (^)(void))completionHandler {
    (void)webView;
    (void)frame;
    NSAlert *alert = [[NSAlert alloc] init];
    alert.messageText = @"JARVIS // NEURAL OPS";
    alert.informativeText = message ?: @"";
    [alert addButtonWithTitle:@"确定"];
    [alert runModal];
    completionHandler();
}

- (void)webView:(WKWebView *)webView
    runJavaScriptConfirmPanelWithMessage:(NSString *)message
                        initiatedByFrame:(WKFrameInfo *)frame
                       completionHandler:(void (^)(BOOL))completionHandler {
    (void)webView;
    (void)frame;
    NSAlert *alert = [[NSAlert alloc] init];
    alert.messageText = @"JARVIS // NEURAL OPS";
    alert.informativeText = message ?: @"";
    [alert addButtonWithTitle:@"确定"];
    [alert addButtonWithTitle:@"取消"];
    NSModalResponse resp = [alert runModal];
    completionHandler(resp == NSAlertFirstButtonReturn);
}

- (void)webView:(WKWebView *)webView
    requestMediaCapturePermissionForOrigin:(WKSecurityOrigin *)origin
                          initiatedByFrame:(WKFrameInfo *)frame
                                      type:(WKMediaCaptureType)type
                           decisionHandler:(void (^)(WKPermissionDecision))decisionHandler API_AVAILABLE(macos(12.0)) {
    (void)webView;
    (void)frame;
    (void)type;
    NSString *host = origin.host.lowercaseString;
    BOOL okHost = [host isEqualToString:@"127.0.0.1"] || [host isEqualToString:@"localhost"];
    BOOL okPort = !self.allowedPort || origin.port == self.allowedPort.integerValue;
    if (okHost && okPort) {
        decisionHandler(WKPermissionDecisionGrant);
    } else {
        decisionHandler(WKPermissionDecisionDeny);
    }
}

@end

int jarvis_macos_runtime_check(void) {
    @autoreleasepool {
        BOOL hasApp = NSClassFromString(@"NSApplication") != nil;
        BOOL hasWeb = NSClassFromString(@"WKWebView") != nil;
        BOOL hasStatus = NSClassFromString(@"NSStatusBar") != nil;
        return (hasApp && hasWeb && hasStatus) ? 1 : 0;
    }
}

void jarvis_macos_show_alert(const char *title_c, const char *message_c) {
    @autoreleasepool {
        NSApplication *app = [NSApplication sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyRegular];
        NSAlert *alert = [[NSAlert alloc] init];
        alert.alertStyle = NSAlertStyleCritical;
        alert.messageText = title_c ? [NSString stringWithUTF8String:title_c] : @"JARVIS";
        alert.informativeText = message_c ? [NSString stringWithUTF8String:message_c] : @"";
        [alert addButtonWithTitle:@"确定"];
        jarvis_activate_app();
        [alert runModal];
    }
}

int jarvis_macos_run_app(const char *boot_url_c, void (*on_terminate)(void)) {
    @autoreleasepool {
        if (!boot_url_c || boot_url_c[0] == '\0') {
            return 2;
        }
        NSString *bootStr = [NSString stringWithUTF8String:boot_url_c];
        NSURL *parsed = [NSURL URLWithString:bootStr];
        if (!parsed || !parsed.host) {
            return 2;
        }

        NSApplication *app = [NSApplication sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyRegular];

        JarvisAppDelegate *delegate = [[JarvisAppDelegate alloc] init];
        delegate.bootURL = bootStr;
        delegate.allowedHost = parsed.host;
        delegate.allowedPort = parsed.port;
        delegate.onTerminate = on_terminate;

        app.delegate = delegate;
        [app run];
        return 0;
    }
}
