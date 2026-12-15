package dev.resonance.ytmusic

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.annotation.Keep
import androidx.core.content.ContextCompat
import java.lang.ref.WeakReference

/**
 * Centralized, R8-safe bidirectional JNI facade (`@Keep`) between `libresonance.so`
 * and Android UI / Media3 `PlaybackForegroundService` / `KeystoreBridge`.
 */
@Keep
object ResonanceNativeBridge {
    const val CMD_PLAY = 1
    const val CMD_PAUSE = 2
    const val CMD_TOGGLE_PLAY_PAUSE = 3
    const val CMD_NEXT = 4
    const val CMD_PREVIOUS = 5
    const val CMD_SEEK_MS = 6
    const val CMD_BECOMING_NOISY = 7
    const val CMD_AUDIO_FOCUS_LOST_TRANSIENT = 8
    const val CMD_AUDIO_FOCUS_GAINED = 9
    const val CMD_STOP = 10

    const val STATE_ERROR = -1
    const val STATE_IDLE = 1
    const val STATE_BUFFERING = 2
    const val STATE_READY = 3
    const val STATE_ENDED = 4
    const val STATE_PLAYING = 5
    const val STATE_PAUSED = 6

    private data class PendingLoadAndPlay(
        val url: String,
        val title: String,
        val artist: String,
        val album: String?,
        val artworkUrl: String?,
        val durationMs: Long,
        val generation: Long,
    )

    private data class PendingVideoLoad(
        val videoId: String,
        val title: String,
        val channelName: String,
        val videoUrl: String,
        val audioUrl: String?,
        val captionUrl: String?,
        val startPositionMs: Long,
        val audioOnly: Boolean,
        val volume: Float,
        val rate: Float,
    )

    @Volatile
    private var appContext: Context? = null

    @Volatile
    private var serviceRef: WeakReference<PlaybackForegroundService>? = null

    /** Last music volume, replayed when the service is (re)bound after a cold start. */
    @Volatile
    private var lastAudioVolume: Float = 1.0f

    @Volatile
    private var activityRef: WeakReference<MainActivity>? = null

    @Volatile
    private var videoPlayingActive: Boolean = false

    private val mainHandler = Handler(Looper.getMainLooper())
    private val pendingLock = Any()
    private var pendingLoad: PendingLoadAndPlay? = null
    private var pendingVideoLoad: PendingVideoLoad? = null

    fun isVideoPlaying(): Boolean = videoPlayingActive

    fun initHost(context: Context) {
        appContext = context.applicationContext
    }

    fun registerActivity(activity: MainActivity) {
        appContext = activity.applicationContext
        activityRef = WeakReference(activity)
    }

    fun unregisterActivity(activity: MainActivity) {
        if (activityRef?.get() === activity) {
            activityRef = null
        }
    }

    fun registerService(service: PlaybackForegroundService) {
        appContext = service.applicationContext
        serviceRef = WeakReference(service)
        // The Rust engine dispatches the persisted volume before Android binds the
        // service; replay it so a cold start does not fall back to 100%.
        mainHandler.post { service.setVolume(lastAudioVolume) }
        val (pendingAudio, pendingVideo) = synchronized(pendingLock) {
            val audioItem = pendingLoad
            val videoItem = pendingVideoLoad
            pendingLoad = null
            pendingVideoLoad = null
            audioItem to videoItem
        }
        if (pendingAudio != null) {
            mainHandler.post {
                service.playFromLoopbackProxy(
                    pendingAudio.url,
                    pendingAudio.title,
                    pendingAudio.artist,
                    pendingAudio.album,
                    pendingAudio.artworkUrl,
                    pendingAudio.durationMs,
                    pendingAudio.generation,
                )
            }
        }
        if (pendingVideo != null) {
            mainHandler.post {
                service.loadVideoStream(
                    pendingVideo.videoId,
                    pendingVideo.title,
                    pendingVideo.channelName,
                    pendingVideo.videoUrl,
                    pendingVideo.audioUrl,
                    pendingVideo.captionUrl,
                    pendingVideo.startPositionMs,
                    pendingVideo.audioOnly,
                    pendingVideo.volume,
                    pendingVideo.rate,
                )
            }
        }
    }

    fun unregisterService(service: PlaybackForegroundService) {
        if (serviceRef?.get() === service) {
            serviceRef = null
        }
    }

    internal fun isLoopbackUrl(rawUrl: String): Boolean {
        val uri = runCatching { Uri.parse(rawUrl) }.getOrNull() ?: return false
        return uri.scheme == "http" && uri.host in setOf("127.0.0.1", "localhost")
    }

    internal fun isAllowedVideoUrl(rawUrl: String): Boolean {
        val trimmed = rawUrl.trim()
        if (trimmed.isEmpty() || trimmed.length > 4096 || trimmed.any { it.isISOControl() }) {
            return false
        }
        val uri = runCatching { Uri.parse(trimmed) }.getOrNull() ?: return false
        return when (uri.scheme) {
            "https" -> !uri.host.isNullOrBlank()
            "http" -> uri.host in setOf("127.0.0.1", "localhost")
            "file" -> !uri.path.isNullOrBlank() && !trimmed.contains("..")
            else -> false
        }
    }

    @JvmStatic
    fun audioLoadAndPlay(
        url: String,
        title: String,
        artist: String,
        album: String,
        artworkUrl: String,
        durationMs: Long,
        generation: Long,
    ) {
        if (!isLoopbackUrl(url)) {
            nativeOnPlaybackState(generation, -1, "Rejected non-loopback stream URL")
            return
        }
        val cleanAlbum = album.ifEmpty { null }
        val cleanArtwork = artworkUrl.ifEmpty { null }
        mainHandler.post {
            val service = serviceRef?.get()
            if (service != null) {
                service.playFromLoopbackProxy(
                    url,
                    title,
                    artist,
                    cleanAlbum,
                    cleanArtwork,
                    durationMs,
                    generation,
                )
            } else {
                synchronized(pendingLock) {
                    pendingLoad = PendingLoadAndPlay(
                        url = url,
                        title = title,
                        artist = artist,
                        album = cleanAlbum,
                        artworkUrl = cleanArtwork,
                        durationMs = durationMs,
                        generation = generation,
                    )
                }
                val ctx = appContext ?: return@post
                ContextCompat.startForegroundService(
                    ctx,
                    Intent(ctx, PlaybackForegroundService::class.java),
                )
            }
        }
    }

    @JvmStatic
    fun audioPlay() {
        mainHandler.post { serviceRef?.get()?.resumePlayback() }
    }

    @JvmStatic
    fun audioPause() {
        mainHandler.post { serviceRef?.get()?.pausePlayback() }
    }

    @JvmStatic
    fun audioStop() {
        mainHandler.post { serviceRef?.get()?.stopPlayback() }
    }

    @JvmStatic
    fun audioSeekMs(positionMs: Long) {
        mainHandler.post { serviceRef?.get()?.seekToMs(positionMs) }
    }

    @JvmStatic
    fun audioSetVolume(volume: Float) {
        lastAudioVolume = volume
        mainHandler.post { serviceRef?.get()?.setVolume(volume) }
    }

    @JvmStatic
    fun audioSetPlaybackSpeed(speed: Float, preservePitch: Boolean) {
        mainHandler.post { serviceRef?.get()?.setPlaybackSpeed(speed, preservePitch) }
    }

    @JvmStatic
    fun audioUpdateDsp(
        loudnessEnabled: Boolean,
        silenceSkipEnabled: Boolean,
        eqGainsDb: FloatArray,
        trackLoudnessDb: Float,
    ) {
        mainHandler.post {
            serviceRef?.get()?.updateDspConfig(
                loudnessEnabled,
                silenceSkipEnabled,
                eqGainsDb,
                trackLoudnessDb,
            )
        }
    }

    @JvmStatic
    fun copyToClipboard(text: String): Boolean {
        val ctx = appContext ?: return false
        return runCatching {
            val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                ?: return false
            cm.setPrimaryClip(ClipData.newPlainText("Raag", text))
            true
        }.getOrDefault(false)
    }

    @JvmStatic
    fun mintBotGuardPoToken(identifier: String): String? {
        val ctx = appContext ?: return null
        return BotGuardAttestationBridge.mintPoTokenBlocking(ctx, identifier)
    }

    @JvmStatic
    fun audioUpdateMetadata(
        title: String,
        artist: String,
        album: String,
        artworkUrl: String,
        playing: Boolean,
        positionMs: Long,
    ) {
        val cleanAlbum = album.ifEmpty { null }
        val cleanArtwork = artworkUrl.ifEmpty { null }
        mainHandler.post {
            serviceRef?.get()?.updateNowPlayingMetadata(
                title,
                artist,
                cleanAlbum,
                cleanArtwork,
                playing,
                positionMs,
            )
        }
    }

    @JvmStatic
    fun keystoreWrite(key: String, plaintext: String): Boolean {
        val ctx = appContext ?: return false
        return KeystoreBridge.writeSecret(ctx, key, plaintext)
    }

    @JvmStatic
    fun keystoreRead(key: String): String? {
        val ctx = appContext ?: return null
        return KeystoreBridge.readSecret(ctx, key)
    }

    @JvmStatic
    fun keystoreDelete(key: String) {
        val ctx = appContext ?: return
        KeystoreBridge.deleteSecret(ctx, key)
    }

    @JvmStatic
    fun launchSignInWebView() {
        mainHandler.post {
            val activity = activityRef?.get()
            if (activity != null) {
                activity.launchGoogleSignInWebView()
            } else {
                val ctx = appContext ?: return@post
                val intent = Intent(ctx, WebViewSignInActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                ctx.startActivity(intent)
            }
        }
    }

    @JvmStatic
    fun videoLoad(
        videoId: String,
        title: String,
        channelName: String,
        videoUrl: String,
        audioUrl: String,
        captionUrl: String,
        startPositionMs: Long,
        audioOnly: Boolean,
        volume: Float,
        rate: Float,
    ) {
        if (!isAllowedVideoUrl(videoUrl)) {
            return
        }
        val cleanAudio = audioUrl.ifEmpty { null }
        if (cleanAudio != null && !isAllowedVideoUrl(cleanAudio)) {
            return
        }
        val cleanCaption = captionUrl.ifEmpty { null }
        if (cleanCaption != null && !isAllowedVideoUrl(cleanCaption)) {
            return
        }
        videoPlayingActive = !audioOnly
        mainHandler.post {
            val service = serviceRef?.get()
            if (service != null) {
                service.loadVideoStream(
                    videoId = videoId,
                    title = title,
                    channelName = channelName,
                    videoUrl = videoUrl,
                    audioUrl = cleanAudio,
                    captionUrl = cleanCaption,
                    startPositionMs = startPositionMs,
                    audioOnly = audioOnly,
                    volume = volume,
                    rate = rate,
                )
            } else {
                synchronized(pendingLock) {
                    pendingVideoLoad = PendingVideoLoad(
                        videoId = videoId,
                        title = title,
                        channelName = channelName,
                        videoUrl = videoUrl,
                        audioUrl = cleanAudio,
                        captionUrl = cleanCaption,
                        startPositionMs = startPositionMs,
                        audioOnly = audioOnly,
                        volume = volume,
                        rate = rate,
                    )
                }
                val ctx = appContext ?: return@post
                ContextCompat.startForegroundService(
                    ctx,
                    Intent(ctx, PlaybackForegroundService::class.java),
                )
            }
        }
    }

    @JvmStatic
    fun videoPlay() {
        videoPlayingActive = true
        mainHandler.post { serviceRef?.get()?.resumePlayback() }
    }

    @JvmStatic
    fun videoPause() {
        videoPlayingActive = false
        mainHandler.post { serviceRef?.get()?.pausePlayback() }
    }

    @JvmStatic
    fun videoStop() {
        videoPlayingActive = false
        mainHandler.post { serviceRef?.get()?.stopPlayback() }
    }

    @JvmStatic
    fun videoSeekMs(positionMs: Long) {
        mainHandler.post { serviceRef?.get()?.seekToMs(positionMs) }
    }

    @JvmStatic
    fun videoSetRate(rate: Float) {
        mainHandler.post { serviceRef?.get()?.setPlaybackSpeed(rate, true) }
    }

    @JvmStatic
    fun videoSetVolume(volume: Float) {
        mainHandler.post { serviceRef?.get()?.setVideoVolume(volume) }
    }

    @JvmStatic
    fun videoSetAudioOnly(audioOnly: Boolean) {
        if (audioOnly) {
            videoPlayingActive = false
        }
        mainHandler.post { serviceRef?.get()?.setVideoAudioOnly(audioOnly) }
    }

    @JvmStatic
    fun videoSetCaption(captionUrl: String) {
        val cleanCaption = captionUrl.ifEmpty { null }
        if (cleanCaption != null && !isAllowedVideoUrl(cleanCaption)) {
            return
        }
        mainHandler.post { serviceRef?.get()?.setVideoCaption(cleanCaption) }
    }

    @JvmStatic
    fun videoSetFullscreen(fullscreen: Boolean) {
        mainHandler.post { activityRef?.get()?.setVideoFullscreen(fullscreen) }
    }

    @JvmStatic
    fun videoSetPip(pip: Boolean) {
        mainHandler.post { activityRef?.get()?.setVideoPictureInPicture(pip) }
    }

    @JvmStatic
    external fun nativeInitHost(
        bridgeClass: Class<ResonanceNativeBridge>,
        filesDir: String,
        cacheDir: String,
    )

    @JvmStatic
    external fun nativeInitPaths(filesDir: String, cacheDir: String)

    @JvmStatic
    external fun nativeOnBackPressed(): Boolean

    @JvmStatic
    external fun nativeOnMediaCommand(opcode: Int, argMs: Long)

    @JvmStatic
    external fun nativeOnPlaybackProgress(generation: Long, positionMs: Long, durationMs: Long)

    @JvmStatic
    external fun nativeOnPlaybackState(generation: Long, stateCode: Int, errorMsg: String?)

    @JvmStatic
    external fun nativeOnAuthCookiesCaptured(cookieHeader: String)

    @JvmStatic
    external fun nativeOnWebViewCancelled()

    @JvmStatic
    external fun nativeGetAutoBrowseChildren(parentId: String): String

    @JvmStatic
    external fun nativeOnAutoPlayTrack(videoId: String)

    @JvmStatic
    external fun nativeOnLocalFolderPicked(treeUri: String)

    init {
        runCatching { System.loadLibrary("nsh") }
        runCatching { System.loadLibrary("resonance") }
    }
}
