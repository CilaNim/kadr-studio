package com.kadr.studio

import android.content.ComponentCallbacks2
import android.content.res.Configuration

/**
 * Forwards Android OS memory pressure levels to the Rust FrameCache/ThumbnailCache.
 * - Moderate levels (>= TRIM_MEMORY_RUNNING_MODERATE / UI_HIDDEN): evict 50%.
 * - Critical levels (>= TRIM_MEMORY_RUNNING_CRITICAL / COMPLETE): clear 100%.
 */
class MemoryTrimListener(
    private val onPressure: (level: Int) -> Unit,
) : ComponentCallbacks2 {
    override fun onConfigurationChanged(newConfig: Configuration) {}

    @Deprecated("Deprecated in Java")
    override fun onLowMemory() {
        onPressure(ComponentCallbacks2.TRIM_MEMORY_COMPLETE)
    }

    override fun onTrimMemory(level: Int) {
        if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_MODERATE) {
            onPressure(level)
        }
    }
}
