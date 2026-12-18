const {
  createRunOncePlugin,
  withAppDelegate,
  withInfoPlist,
  withPodfile,
} = require("@expo/config-plugins");

const MARKER = "nozy-ios27-scene";

const SCENE_PREFIX = `
static NSDictionary *NozySceneLaunchOptions;
static UIWindowScene *NozyWindowScene;

static void NozyShowReactWindow(AppDelegate *app)
{
  if (app.window != nil && app.window.rootViewController != nil) {
    return;
  }
  if (app.rootViewFactory == nil || NozyWindowScene == nil) {
    return;
  }
  UIView *rootView = [app.rootViewFactory viewWithModuleName:app.moduleName
                                          initialProperties:app.initialProps
                                              launchOptions:NozySceneLaunchOptions];
  UIWindow *window = [[UIWindow alloc] initWithWindowScene:NozyWindowScene];
  app.window = window;
  UIViewController *rootViewController = [app createRootViewController];
  [app setRootView:rootView toRootViewController:rootViewController];
  window.rootViewController = rootViewController;
  [window makeKeyAndVisible];
  id<UIWindowSceneDelegate> sceneDelegate = (id<UIWindowSceneDelegate>)NozyWindowScene.delegate;
  if (sceneDelegate != nil) {
    sceneDelegate.window = window;
  }
}
`;

const SCENE_DELEGATE = `
// ${MARKER}: Objective-C class name is SceneDelegate. A Swift-style module prefix does not resolve.
@interface SceneDelegate : UIResponder <UIWindowSceneDelegate>
@property (nonatomic, strong) UIWindow *window;
@end

@implementation SceneDelegate

- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session options:(UISceneConnectionOptions *)connectionOptions
{
  if ([scene isKindOfClass:[UIWindowScene class]]) {
    NozyWindowScene = (UIWindowScene *)scene;
    AppDelegate *appDelegate = (AppDelegate *)UIApplication.sharedApplication.delegate;
    NozyShowReactWindow(appDelegate);
    self.window = appDelegate.window;
  }
  AppDelegate *appDelegate = (AppDelegate *)UIApplication.sharedApplication.delegate;
  for (UIOpenURLContext *context in connectionOptions.URLContexts) {
    [appDelegate application:UIApplication.sharedApplication openURL:context.URL options:@{}];
  }
  for (NSUserActivity *activity in connectionOptions.userActivities) {
    [appDelegate application:UIApplication.sharedApplication
        continueUserActivity:activity
          restorationHandler:^(NSArray<id<UIUserActivityRestoring>> * __nullable restorableObjects) {
          }];
  }
}

- (void)scene:(UIScene *)scene openURLContexts:(NSSet<UIOpenURLContext *> *)URLContexts
{
  AppDelegate *appDelegate = (AppDelegate *)UIApplication.sharedApplication.delegate;
  for (UIOpenURLContext *context in URLContexts) {
    [appDelegate application:UIApplication.sharedApplication openURL:context.URL options:@{}];
  }
}

- (void)scene:(UIScene *)scene continueUserActivity:(NSUserActivity *)userActivity
{
  AppDelegate *appDelegate = (AppDelegate *)UIApplication.sharedApplication.delegate;
  [appDelegate application:UIApplication.sharedApplication
      continueUserActivity:userActivity
        restorationHandler:^(NSArray<id<UIUserActivityRestoring>> * __nullable restorableObjects) {
        }];
}

@end
`;

const DEPLOYMENT_MARKER = "nozy-ios15-deployment-target";

const DEPLOYMENT_SNIPPET = `
    # ${DEPLOYMENT_MARKER}: Xcode 27 rejects resource bundles still set to iOS 13.4.
    installer.pods_project.targets.each do |target|
      target.build_configurations.each do |config|
        deployment_target = config.build_settings['IPHONEOS_DEPLOYMENT_TARGET']
        if deployment_target.nil? || deployment_target.to_f < 15.1
          config.build_settings['IPHONEOS_DEPLOYMENT_TARGET'] = '15.1'
        end
      end
    end

    # Xcode 27's clang rejects fmt 11.0.2 consteval format strings.
    fmt_base = File.join(installer.sandbox.pod_dir('fmt').to_s, 'include', 'fmt', 'base.h')
    unless File.exist?(fmt_base)
      found = Dir.glob(File.join(installer.sandbox.root.to_s, '**', 'base.h')).find do |path|
        path.include?('/fmt/') && File.read(path).include?('FMT_USE_CONSTEVAL')
      end
      fmt_base = found
    end
    if fmt_base.nil?
      Pod::UI.puts "nozy: fmt base.h was not under #{installer.sandbox.root}"
      raise 'fmt base.h was not installed, so Xcode 27 cannot compile fmt'
    end
    fmt_src = File.read(fmt_base)
    unless fmt_src.include?('nozy-fmt-consteval')
      patched = fmt_src.gsub(
        /#\\s*define FMT_USE_CONSTEVAL 1/,
        '# define FMT_USE_CONSTEVAL 0 // nozy-fmt-consteval'
      )
      if patched == fmt_src
        Pod::UI.puts "nozy: FMT_USE_CONSTEVAL 1 was missing in #{fmt_base}"
        raise 'fmt base.h has no FMT_USE_CONSTEVAL 1, so Xcode 27 cannot compile it'
      end
      File.write(fmt_base, patched)
      Pod::UI.puts "nozy: disabled FMT_USE_CONSTEVAL in #{fmt_base}"
    end
`;

function postInstallEnd(contents) {
  const post = "post_install do |installer|";
  const start = contents.indexOf(post);
  if (start < 0) return -1;
  const rest = contents.slice(start);
  const token = /\b(?:do|end)\b/g;
  let depth = 0;
  let match;
  while ((match = token.exec(rest))) {
    depth += match[0] === "do" ? 1 : -1;
    if (depth === 0) return start + match.index;
  }
  return -1;
}

function withIos15DeploymentTarget(config) {
  return withPodfile(config, (config) => {
    if (config.modResults.contents.includes(DEPLOYMENT_MARKER)) {
      return config;
    }
    const insertAt = postInstallEnd(config.modResults.contents);
    if (insertAt < 0) {
      throw new Error("Podfile post_install was not found, so the iOS 15.1 deployment target was not set.");
    }
    config.modResults.contents =
      config.modResults.contents.slice(0, insertAt) +
      DEPLOYMENT_SNIPPET +
      config.modResults.contents.slice(insertAt);
    return config;
  });
}

function applyAppDelegateScene(contents) {
  if (contents.includes(MARKER)) {
    return contents;
  }
  const launch = "didFinishLaunchingWithOptions:";
  const launchAt = contents.indexOf(launch);
  const brace = launchAt < 0 ? -1 : contents.indexOf("{", launchAt);
  if (brace < 0) {
    throw new Error(
      "AppDelegate has no didFinishLaunchingWithOptions, so the iOS scene window was not wired.",
    );
  }
  if (contents.indexOf("@implementation AppDelegate") < 0) {
    throw new Error("AppDelegate has no @implementation, so the iOS scene window was not wired.");
  }
  if (contents.lastIndexOf("@end") < 0) {
    throw new Error("AppDelegate has no @end, so the iOS 27 scene methods were not added.");
  }
  const launchReturn =
    "return [super application:application didFinishLaunchingWithOptions:launchOptions];";
  if (!contents.includes(launchReturn)) {
    throw new Error(
      "AppDelegate does not return from didFinishLaunching, so the scene window was not wired.",
    );
  }
  const withLaunch = contents
    .slice(0, brace + 1)
    .concat(
      "\n  self.automaticallyLoadReactNativeWindow = NO;\n  NozySceneLaunchOptions = launchOptions;",
      contents.slice(brace + 1),
    )
    .replace(
      launchReturn,
      "BOOL nozyLaunch = [super application:application didFinishLaunchingWithOptions:launchOptions];\n  NozyShowReactWindow(self);\n  return nozyLaunch;",
    );
  const withPrefix = withLaunch.replace(
    "@implementation AppDelegate",
    `${SCENE_PREFIX}\n@implementation AppDelegate`,
  );
  if (!/\n@end\s*$/.test(withPrefix)) {
    throw new Error("AppDelegate has no final @end, so SceneDelegate was not added.");
  }
  const next = withPrefix.replace(/\n@end\s*$/, `\n@end\n${SCENE_DELEGATE}\n`);
  if (
    !next.includes(MARKER) ||
    !next.includes("initWithWindowScene:") ||
    !next.includes("@implementation SceneDelegate") ||
    !next.includes("sceneDelegate.window = window") ||
    !next.includes("self.window = appDelegate.window")
  ) {
    throw new Error("SceneDelegate was not added to AppDelegate.");
  }
  return next;
}

function withIos27Scene(config) {
  config = withIos15DeploymentTarget(config);
  config = withInfoPlist(config, (config) => {
    config.modResults.UIApplicationSceneManifest = {
      UIApplicationSupportsMultipleScenes: false,
      UISceneConfigurations: {
        UIWindowSceneSessionRoleApplication: [
          {
            UISceneConfigurationName: "Default Configuration",
            UISceneDelegateClassName: "SceneDelegate",
          },
        ],
      },
    };
    return config;
  });

  config = withAppDelegate(config, (config) => {
    const language = config.modResults.language;
    if (language !== "objc" && language !== "objcpp") {
      throw new Error(
        "iOS 27 scene support expects the Expo SDK 52 Objective-C AppDelegate.",
      );
    }
    config.modResults.contents = applyAppDelegateScene(config.modResults.contents);
    return config;
  });

  return config;
}

const plugin = createRunOncePlugin(withIos27Scene, "with-ios-27-scene", "1.4.0");
module.exports = plugin;
module.exports.applyAppDelegateScene = applyAppDelegateScene;
