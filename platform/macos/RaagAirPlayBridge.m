// Native macOS AirPlay 2 bridge (`platform/macos/RaagAirPlayBridge.m`).
// Links against AppKit, AVFoundation, and AVKit when compiled into the macOS app bundle.

#import "RaagAirPlayBridge.h"
#import <AVFoundation/AVFoundation.h>
#import <AVKit/AVKit.h>
#import <AppKit/AppKit.h>

@interface RaagAirPlayController : NSObject <AVRoutePickerViewDelegate>
@property(nonatomic, strong) AVPlayer *player;
@property(nonatomic, strong) AVRoutePickerView *pickerView;
+ (instancetype)shared;
@end

@implementation RaagAirPlayController

+ (instancetype)shared {
    static RaagAirPlayController *instance = nil;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        instance = [[RaagAirPlayController alloc] init];
    });
    return instance;
}

- (instancetype)init {
    self = [super init];
    if (self) {
        _player = [[AVPlayer alloc] init];
        _player.allowsExternalPlayback = YES;
        _player.usesExternalPlaybackWhileExternalScreenIsActive = YES;
    }
    return self;
}

- (void)presentPicker {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!self.pickerView) {
            self.pickerView = [[AVRoutePickerView alloc] initWithFrame:NSMakeRect(0, 0, 32, 32)];
            self.pickerView.delegate = self;
            self.pickerView.player = self.player;
            self.pickerView.routePickerButtonStyle = AVRoutePickerViewButtonStylePlain;
        }
        NSWindow *keyWindow = [NSApp keyWindow] ?: [[NSApp windows] firstObject];
        if (keyWindow && self.pickerView.superview != keyWindow.contentView) {
            [self.pickerView removeFromSuperview];
            self.pickerView.frame = NSMakeRect(16, 16, 1, 1);
            [keyWindow.contentView addSubview:self.pickerView];
        }
        for (NSView *subview in self.pickerView.subviews) {
            if ([subview isKindOfClass:[NSButton class]]) {
                [(NSButton *)subview performClick:nil];
                break;
            }
        }
    });
}

@end

bool raag_macos_airplay_present_picker(const char *preferred_device_utf8) {
    (void)preferred_device_utf8;
    [[RaagAirPlayController shared] presentPicker];
    return true;
}

bool raag_macos_airplay_load_media(const char *stream_url_utf8, uint64_t start_ms, bool autoplay) {
    if (!stream_url_utf8) {
        return false;
    }
    NSString *urlString = [NSString stringWithUTF8String:stream_url_utf8];
    NSURL *url = [NSURL URLWithString:urlString];
    if (!url) {
        return false;
    }
    dispatch_async(dispatch_get_main_queue(), ^{
        AVPlayer *player = [RaagAirPlayController shared].player;
        AVPlayerItem *item = [AVPlayerItem playerItemWithURL:url];
        [player replaceCurrentItemWithPlayerItem:item];
        if (start_ms > 0) {
            CMTime target = CMTimeMake((int64_t)start_ms, 1000);
            [player seekToTime:target];
        }
        if (autoplay) {
            [player play];
        }
    });
    return true;
}

bool raag_macos_airplay_play(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [[RaagAirPlayController shared].player play];
    });
    return true;
}

bool raag_macos_airplay_pause(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [[RaagAirPlayController shared].player pause];
    });
    return true;
}

bool raag_macos_airplay_seek_ms(uint64_t position_ms) {
    dispatch_async(dispatch_get_main_queue(), ^{
        CMTime target = CMTimeMake((int64_t)position_ms, 1000);
        [[RaagAirPlayController shared].player seekToTime:target];
    });
    return true;
}

bool raag_macos_airplay_set_volume(float volume) {
    float clamped = volume < 0.0f ? 0.0f : (volume > 1.0f ? 1.0f : volume);
    dispatch_async(dispatch_get_main_queue(), ^{
        [RaagAirPlayController shared].player.volume = clamped;
    });
    return true;
}

bool raag_macos_airplay_set_muted(bool muted) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [RaagAirPlayController shared].player.muted = muted;
    });
    return true;
}

bool raag_macos_airplay_disconnect(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        AVPlayer *player = [RaagAirPlayController shared].player;
        [player pause];
        [player replaceCurrentItemWithPlayerItem:nil];
    });
    return true;
}
