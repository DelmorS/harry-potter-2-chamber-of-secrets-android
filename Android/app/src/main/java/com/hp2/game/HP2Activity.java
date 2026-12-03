package com.hp2.game;

import android.os.Build;
import android.os.Bundle;
import android.view.Display;
import android.view.View;
import android.view.WindowManager;

import org.libsdl.app.SDLActivity;

/** Loads libSDL2.so and libmain.so (crates/hp2-android) through SDLActivity. */
public class HP2Activity extends SDLActivity {
    @Override
    protected String[] getLibraries() {
        return new String[] { "SDL2", "main" };
    }

    /**
     * From {@link SetupActivity}: the game data folder as the engine's -datadir, and the saves/logs
     * folder as --app-root (taken out again by SDL_main in crates/hp2-android).
     */
    @Override
    protected String[] getArguments() {
        java.util.List<String> args = new java.util.ArrayList<>();
        String dataDir = getIntent().getStringExtra(SetupActivity.EXTRA_DATA_DIR);
        if (dataDir != null) {
            args.add("-datadir=" + dataDir);
        }
        String appRoot = getIntent().getStringExtra(SetupActivity.EXTRA_APP_ROOT);
        if (appRoot != null) {
            args.add("--app-root=" + appRoot);
        }
        return args.toArray(new String[0]);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        preferFastestRefreshRate();
        hideSystemBars();
    }

    /** The system shows the status/navigation bars again after the app is resumed. */
    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            hideSystemBars();
        }
    }

    @SuppressWarnings("deprecation")
    private void hideSystemBars() {
        getWindow().getDecorView().setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                        | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                        | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
    }

    /**
     * Without a preference the system runs a game window at 60 Hz even on a 120 Hz panel, and
     * the engine presents with vsync, so it could never exceed 60 fps. Picks the display mode
     * with the highest refresh rate at the current resolution.
     */
    private void preferFastestRefreshRate() {
        Display display = getWindowManager().getDefaultDisplay();
        Display.Mode current = display.getMode();
        Display.Mode best = current;
        for (Display.Mode mode : display.getSupportedModes()) {
            if (mode.getPhysicalWidth() == current.getPhysicalWidth()
                    && mode.getPhysicalHeight() == current.getPhysicalHeight()
                    && mode.getRefreshRate() > best.getRefreshRate()) {
                best = mode;
            }
        }
        WindowManager.LayoutParams params = getWindow().getAttributes();
        params.preferredDisplayModeId = best.getModeId();
        params.preferredRefreshRate = best.getRefreshRate();
        getWindow().setAttributes(params);
    }
}
