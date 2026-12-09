// Native macOS AirPlay 2 AVRoutePickerView + AVPlayer external playback bridge.
#ifndef RAAG_AIRPLAY_BRIDGE_H
#define RAAG_AIRPLAY_BRIDGE_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

bool raag_macos_airplay_present_picker(const char *preferred_device_utf8);
bool raag_macos_airplay_load_media(const char *stream_url_utf8, uint64_t start_ms, bool autoplay);
bool raag_macos_airplay_play(void);
bool raag_macos_airplay_pause(void);
bool raag_macos_airplay_seek_ms(uint64_t position_ms);
bool raag_macos_airplay_set_volume(float volume);
bool raag_macos_airplay_set_muted(bool muted);
bool raag_macos_airplay_disconnect(void);

#ifdef __cplusplus
}
#endif

#endif // RAAG_AIRPLAY_BRIDGE_H
