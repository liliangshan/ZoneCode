#import <Foundation/Foundation.h>
#import <UserNotifications/UserNotifications.h>

// No project path, task text or authority to perform an action is placed in a notification.
typedef void (*ZCReply)(const char *, int);
static ZCReply callback;
@interface ZCNoticeDelegate : NSObject <UNUserNotificationCenterDelegate>
@end
@implementation ZCNoticeDelegate
- (void)userNotificationCenter:(UNUserNotificationCenter *)center willPresentNotification:(UNNotification *)notice withCompletionHandler:(void (^)(UNNotificationPresentationOptions))done {
    done(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList);
}
- (void)userNotificationCenter:(UNUserNotificationCenter *)center didReceiveNotificationResponse:(UNNotificationResponse *)response withCompletionHandler:(void (^)(void))done {
    if ([response.actionIdentifier isEqualToString:UNNotificationDefaultActionIdentifier]) {
        callback(response.notification.request.identifier.UTF8String, 1);
    }
    done();
}
@end
static ZCNoticeDelegate *delegate;
// Running an unbundled executable must not trigger a framework assertion or a permission request.
int zc_install(ZCReply reply) {
    if (!NSBundle.mainBundle.bundleIdentifier || ![NSBundle.mainBundle.bundlePath.pathExtension isEqualToString:@"app"]) return 0;
    @try {
        callback = reply;
        delegate = [ZCNoticeDelegate new];
        UNUserNotificationCenter.currentNotificationCenter.delegate = delegate;
        return 1;
    } @catch (NSException *exception) { return 0; }
}
void zc_notify(const char *key, const char *title, const char *body) {
    @autoreleasepool {
        NSString *identifier = [NSString stringWithUTF8String:key];
        UNMutableNotificationContent *content = [UNMutableNotificationContent new];
        content.title = [NSString stringWithUTF8String:title];
        content.body = [NSString stringWithUTF8String:body];
        dispatch_async(dispatch_get_main_queue(), ^{
            UNUserNotificationCenter *center = UNUserNotificationCenter.currentNotificationCenter;
            [center requestAuthorizationWithOptions:UNAuthorizationOptionAlert completionHandler:^(BOOL granted, NSError *error) {
                if (!granted || error) { callback(identifier.UTF8String, 0); return; }
                UNNotificationRequest *request = [UNNotificationRequest requestWithIdentifier:identifier content:content trigger:nil];
                [center addNotificationRequest:request withCompletionHandler:^(NSError *err) {
                    if (err) callback(identifier.UTF8String, 0);
                }];
            }];
        });
    }
}
