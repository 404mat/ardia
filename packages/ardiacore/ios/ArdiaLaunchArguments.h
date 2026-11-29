#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

FOUNDATION_EXPORT NSUInteger ArdiaUserDataDirectorySwitchSpan(const char *_Nullable argument, const char *_Nullable following)
    NS_SWIFT_UNAVAILABLE("used by the engine launch only");
FOUNDATION_EXPORT BOOL ArdiaSwitchTerminator(const char *_Nullable argument) NS_SWIFT_UNAVAILABLE("used by the engine launch only");
FOUNDATION_EXPORT BOOL ArdiaSwitchNameHasPrefix(const char *_Nullable argument, const char *prefix)
    NS_SWIFT_UNAVAILABLE("used by the engine launch only");
FOUNDATION_EXPORT BOOL ArdiaMediaAutoAcceptSwitch(const char *_Nullable argument) NS_SWIFT_UNAVAILABLE("used by the engine launch only");
FOUNDATION_EXPORT NSUInteger ArdiaForwardedArguments(int argc, const char *_Nullable const *_Nullable argv, BOOL background,
                                                     const char *_Nullable *_Nonnull out) NS_SWIFT_UNAVAILABLE("used by the engine launch only");

NS_ASSUME_NONNULL_END
