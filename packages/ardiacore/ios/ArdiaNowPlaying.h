#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

@interface ArdiaNowPlaying : NSObject

@property(nonatomic, readonly, nullable) NSString *frame;
@property(nonatomic, readonly, nullable) NSDictionary *selected;
@property(nonatomic, readonly) BOOL isEmpty;
@property(nonatomic, readonly, nullable) NSString *routedFrame;
@property(nonatomic, readonly) NSString *commandFrame;

- (nullable NSDictionary *)noteFrame:(NSString *)frame page:(nullable id)page main:(BOOL)main;
- (nullable NSDictionary *)noteFrame:(NSString *)frame page:(nullable id)page main:(BOOL)main routed:(nullable NSString *)routed;
- (BOOL)route:(nullable NSString *)routed;
- (BOOL)reset;

@end

NS_ASSUME_NONNULL_END
