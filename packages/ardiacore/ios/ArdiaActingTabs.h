#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

extern const NSUInteger ArdiaActingTabsMax;
extern const NSUInteger ArdiaActingTabIdMaxLength;
extern const NSUInteger ArdiaActingSessionMaxLength;

BOOL ArdiaActingEpochFrom(id _Nullable value, double *out);

@interface ArdiaActingTabs : NSObject

@property(class, nonatomic, readonly) ArdiaActingTabs *shared;

+ (uint64_t)newOwner;

@property(nonatomic, readonly) uint64_t owner;
@property(nonatomic, readonly) NSString *session;
@property(nonatomic, readonly) double revision;
@property(nonatomic, readonly) NSSet<NSString *> *tabs;
@property(nonatomic, readonly) NSUInteger epochsKept;

- (NSSet<NSString *> *)claimOwner:(uint64_t)owner;
- (NSDictionary *)setTabs:(nullable id)tabs
                 revision:(nullable id)revision
                  session:(nullable id)session
                    owner:(uint64_t)owner
                  changed:(NSSet<NSString *> *_Nullable *_Nullable)changed;
- (NSSet<NSString *> *)endSessionOfOwner:(uint64_t)owner;
- (void)forgetTab:(nullable NSString *)tab;
- (BOOL)isActing:(nullable NSString *)tab;
- (double)epochOf:(nullable NSString *)tab;
- (BOOL)epoch:(double)epoch isCurrentFor:(nullable NSString *)tab;

@end

NS_ASSUME_NONNULL_END
