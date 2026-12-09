// SPDX-License-Identifier: GPL-3.0-or-later
// C ABI header matching `platform/ios.rs` (`IosHostCallbackTable` and FFI entry points).

#ifndef RAAG_FFI_H
#define RAAG_FFI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct IosHostCallbackTable {
    bool (*activate_audio_session)(void);
    bool (*load_and_play_url)(
        const char *url,
        const char *title,
        const char *artist,
        uint64_t duration_ms
    );
    bool (*set_playing)(bool playing);
    bool (*seek_ms)(uint64_t position_ms);
    bool (*set_volume)(float volume);
    bool (*stop_playback)(void);
    void (*update_now_playing)(
        const char *title,
        const char *artist,
        const char *album,
        const char *artwork_url,
        uint64_t duration_ms,
        uint64_t position_ms,
        bool playing
    );
    ssize_t (*keychain_load)(char *out_buf, size_t buf_len);
    bool (*keychain_save)(const char *json_utf8);
    bool (*keychain_clear)(void);
    ssize_t (*app_attest_mint)(
        const char *binding_utf8,
        char *out_buf,
        size_t buf_len
    );
    void (*carplay_update_tab)(const char *tab_id, const char *tracks_json);
    bool (*copy_to_pasteboard)(const char *text_utf8);
} IosHostCallbackTable;

/// Registers the Swift host callbacks with the Rust `platform/ios.rs` bridge.
void raag_ios_register_host_callbacks(IosHostCallbackTable table);

/// Dispatches an iOS media/interruption/CarPlay command into Rust.
/// Codes: 1=Play, 2=Pause, 3=Toggle, 4=Next, 5=Prev, 6=SeekMs, 7=Stop,
///        8=FocusLostTransient, 9=FocusGained, 10=BecomingNoisy.
bool raag_ios_dispatch_media_command(int32_t cmd_code, int64_t seek_ms);

#ifdef __cplusplus
}
#endif

#endif /* RAAG_FFI_H */
