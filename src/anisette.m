#import <Foundation/Foundation.h>
#include <sys/sysctl.h>

// AOSKit is private. Resolve it at runtime so an OS update cannot prevent launch.
@protocol FerryAOSUtilities <NSObject>
+ (NSDictionary *)retrieveOTPHeadersForDSID:(NSString *)dsid;
+ (NSString *)machineUDID;
@end

static NSString *systemValue(const char *name) {
    char value[256] = {0};
    size_t size = sizeof(value);
    if (sysctlbyname(name, value, &size, NULL, 0) || !size || value[size - 1]) return nil;
    return [NSString stringWithUTF8String:value];
}

static NSDictionary *clientInfo(void) {
    NSString *model = systemValue("hw.model");
    NSString *version = systemValue("kern.osproductversion");
    NSString *build = systemValue("kern.osversion");
    NSString *darwin = systemValue("kern.osrelease");
    NSBundle *network = [NSBundle bundleWithPath:@"/System/Library/Frameworks/CFNetwork.framework"];
    NSString *cf = [network objectForInfoDictionaryKey:@"CFBundleVersion"];
    if (!model.length || !version.length || !build.length || !darwin.length || !cf.length) return nil;
    return @{
        @"client_info": [NSString stringWithFormat:
            @"<%@> <Mac OS X;%@;%@> <com.apple.AuthKit/1 (com.apple.akd/1.0)>",
            model, version, build],
        @"user_agent": [NSString stringWithFormat:@"akd/1.0 CFNetwork/%@ Darwin/%@", cf, darwin]
    };
}

static NSDictionary *headers(void) {
    NSBundle *kit = [NSBundle bundleWithPath:@"/System/Library/PrivateFrameworks/AOSKit.framework"];
    if (![kit loadAndReturnError:NULL]) return nil;
    Class<FerryAOSUtilities> aos = (Class<FerryAOSUtilities>)NSClassFromString(@"AOSUtilities");
    if (![aos respondsToSelector:@selector(retrieveOTPHeadersForDSID:)] ||
        ![aos respondsToSelector:@selector(machineUDID)]) return nil;

    NSDictionary *response = [aos retrieveOTPHeadersForDSID:@"-2"];
    if (![response isKindOfClass:NSDictionary.class]) return nil;
    NSString *machine = response[@"X-Apple-MD-M"];
    NSString *otp = response[@"X-Apple-MD"];
    NSString *device = [aos machineUDID];
    if (![machine isKindOfClass:NSString.class] || ![otp isKindOfClass:NSString.class] ||
        ![device isKindOfClass:NSString.class]) return nil;
    id routing = response[@"X-Apple-MD-RINFO"] ?: response[@"X-Apple-I-MD-RINFO"];
    if ([routing isKindOfClass:NSNumber.class]) routing = [routing stringValue];
    return @{@"machine": machine, @"otp": otp, @"device": device, @"routing": routing ?: @"0"};
}

// Copy into caller-owned memory before the autorelease pool drains.
size_t ferry_anisette(int info, void *out, size_t capacity) {
    @autoreleasepool {
        @try {
            NSDictionary *fields = info ? clientInfo() : headers();
            if (!fields) return 0;
            NSData *json = [NSJSONSerialization dataWithJSONObject:fields options:0 error:NULL];
            if (!json.length || json.length > capacity) return 0;
            [json getBytes:out length:json.length];
            return json.length;
        } @catch (NSException *exception) {
            return 0;
        }
    }
}
