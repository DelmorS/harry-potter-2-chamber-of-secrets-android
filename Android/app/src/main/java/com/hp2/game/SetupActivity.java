package com.hp2.game;

import android.Manifest;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.provider.DocumentsContract;
import android.provider.Settings;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.io.File;

/**
 * Launcher screen. The game data (the imported Retail folder with System/Default.ini) is copied by
 * the user into the app's own obb or external files dir, which the app reads directly (no FUSE,
 * unlike a folder elsewhere in shared storage, which made loading ~2.5x slower). Saves, settings
 * and logs go to a folder the user picks once (needs "All files access"), so they survive an
 * uninstall. Starts {@link HP2Activity} with {@code -datadir=} and {@code --app-root=}; on later
 * launches it goes straight to the game while everything is still in place.
 */
public class SetupActivity extends Activity {
    static final String EXTRA_DATA_DIR = "com.hp2.game.DATA_DIR";
    static final String EXTRA_APP_ROOT = "com.hp2.game.APP_ROOT";
    /** Set by the "Saves folder" launcher shortcut: always show this screen. */
    static final String EXTRA_CHOOSE = "com.hp2.game.CHOOSE_FOLDER";

    private static final String PREFS = "hp2_setup";
    private static final String KEY_SAVES_DIR = "saves_dir";
    private static final int REQUEST_PICK_FOLDER = 1;
    private static final int REQUEST_STORAGE_PERMISSION = 2;

    private TextView dataState;
    private TextView permissionState;
    private Button permissionButton;
    private TextView savesState;
    private Button savesButton;
    private Button playButton;
    private TextView message;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        boolean choose = getIntent().getBooleanExtra(EXTRA_CHOOSE, false);
        if (!choose && savedInstanceState == null && ready()) {
            startGame();
            return;
        }
        buildUi();
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (playButton != null) {
            refresh();
        }
    }

    private boolean ready() {
        return findDataDir() != null && hasFileAccess() && savesDir() != null;
    }

    private void startGame() {
        Intent intent = new Intent(this, HP2Activity.class);
        intent.putExtra(EXTRA_DATA_DIR, findDataDir().getAbsolutePath());
        intent.putExtra(EXTRA_APP_ROOT, savesDir().getAbsolutePath());
        startActivity(intent);
        finish();
    }

    private SharedPreferences prefs() {
        return getSharedPreferences(PREFS, MODE_PRIVATE);
    }

    // ---- Game data ---------------------------------------------------------------------------

    /** Where the user may put the Retail folder, in the order they are checked. */
    private File[] dataCandidates() {
        File obb = getObbDir();
        File files = getExternalFilesDir(null);
        return new File[] {
            obb == null ? null : new File(obb, "Retail"),
            obb == null ? null : new File(obb, "Data/Retail"),
            obb,
            files == null ? null : new File(files, "Retail"),
            files == null ? null : new File(files, "harry-potter-2/Data/Retail"),
            files,
        };
    }

    private File findDataDir() {
        for (File candidate : dataCandidates()) {
            if (candidate != null && isGameData(candidate)) {
                return candidate;
            }
        }
        return null;
    }

    /** The same check the engine makes for {@code -datadir}. */
    private static boolean isGameData(File folder) {
        File ini = new File(folder, "System/Default.ini");
        return ini.isFile() && ini.canRead();
    }

    /** Shared-storage form of a path, as it shows when the phone is opened on a PC. */
    private static String shown(File file) {
        String path = file.getAbsolutePath();
        String root = Environment.getExternalStorageDirectory().getAbsolutePath();
        return path.startsWith(root + "/") ? path.substring(root.length() + 1) : path;
    }

    // ---- File access -------------------------------------------------------------------------

    private boolean hasFileAccess() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            return Environment.isExternalStorageManager();
        }
        return checkSelfPermission(Manifest.permission.READ_EXTERNAL_STORAGE)
                == PackageManager.PERMISSION_GRANTED
                && checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE)
                == PackageManager.PERMISSION_GRANTED;
    }

    private void requestFileAccess() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            try {
                startActivity(new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                        Uri.parse("package:" + getPackageName())));
            } catch (ActivityNotFoundException e) {
                startActivity(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
            }
        } else {
            requestPermissions(new String[] { Manifest.permission.READ_EXTERNAL_STORAGE,
                    Manifest.permission.WRITE_EXTERNAL_STORAGE }, REQUEST_STORAGE_PERMISSION);
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(requestCode, permissions, results);
        refresh();
    }

    // ---- Saves folder ------------------------------------------------------------------------

    /** The chosen saves/logs folder while it still exists, else null. */
    private File savesDir() {
        String saved = prefs().getString(KEY_SAVES_DIR, null);
        if (saved == null) {
            return null;
        }
        File folder = new File(saved);
        return folder.isDirectory() ? folder : null;
    }

    private void pickFolder() {
        try {
            startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), REQUEST_PICK_FOLDER);
        } catch (ActivityNotFoundException e) {
            showMessage(getString(R.string.setup_no_picker));
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != REQUEST_PICK_FOLDER || resultCode != RESULT_OK || data == null
                || data.getData() == null) {
            return;
        }
        File picked = treeUriToFile(data.getData());
        if (picked == null) {
            showMessage(getString(R.string.setup_bad_location));
            return;
        }
        prefs().edit().putString(KEY_SAVES_DIR, picked.getAbsolutePath()).apply();
        if (ready()) {
            startGame();
        } else {
            refresh();
        }
    }

    /**
     * Maps a folder picked in the system picker ({@code primary:Games/HP2} or
     * {@code 1234-ABCD:HP2} for an SD card) to its file system path.
     */
    private static File treeUriToFile(Uri tree) {
        String id;
        try {
            id = DocumentsContract.getTreeDocumentId(tree);
        } catch (IllegalArgumentException e) {
            return null;
        }
        int colon = id.indexOf(':');
        if (colon < 0) {
            return null;
        }
        String volume = id.substring(0, colon);
        String relative = id.substring(colon + 1);
        File base = "primary".equalsIgnoreCase(volume)
                ? Environment.getExternalStorageDirectory()
                : new File("/storage/" + volume);
        File folder = relative.isEmpty() ? base : new File(base, relative);
        return folder.isDirectory() ? folder : null;
    }

    // ---- UI ----------------------------------------------------------------------------------

    private void buildUi() {
        int pad = dp(24);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(pad, pad, pad, pad);
        column.setGravity(Gravity.CENTER_HORIZONTAL);

        TextView title = text(getString(R.string.setup_title), 24);
        title.setTypeface(Typeface.DEFAULT_BOLD);
        column.addView(title);

        dataState = text("", 16);
        column.addView(spaced(dataState, dp(20)));
        Button recheck = new Button(this);
        recheck.setText(R.string.setup_recheck);
        recheck.setOnClickListener(v -> refresh());
        column.addView(spaced(recheck, dp(8)));

        permissionState = text("", 16);
        column.addView(spaced(permissionState, dp(20)));
        permissionButton = new Button(this);
        permissionButton.setText(R.string.setup_grant);
        permissionButton.setOnClickListener(v -> requestFileAccess());
        column.addView(spaced(permissionButton, dp(8)));

        savesState = text("", 16);
        column.addView(spaced(savesState, dp(20)));
        savesButton = new Button(this);
        savesButton.setText(R.string.setup_pick);
        savesButton.setOnClickListener(v -> pickFolder());
        column.addView(spaced(savesButton, dp(8)));

        playButton = new Button(this);
        playButton.setText(R.string.setup_play);
        playButton.setOnClickListener(v -> {
            if (ready()) {
                startGame();
            } else {
                refresh();
            }
        });
        column.addView(spaced(playButton, dp(24)));

        message = text("", 15);
        message.setTextColor(Color.rgb(255, 140, 120));
        message.setVisibility(View.GONE);
        column.addView(spaced(message, dp(16)));

        ScrollView scroll = new ScrollView(this);
        scroll.setBackgroundColor(Color.rgb(20, 18, 28));
        scroll.setFillViewport(true);
        scroll.addView(column, new ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        setContentView(scroll);
        refresh();
    }

    private void refresh() {
        File data = findDataDir();
        if (data != null) {
            dataState.setText(getString(R.string.setup_data_found, shown(data)));
        } else {
            File obb = getObbDir();
            File files = getExternalFilesDir(null);
            dataState.setText(getString(R.string.setup_data_missing,
                    obb == null ? "Android/obb/" + getPackageName() : shown(obb),
                    files == null ? "Android/data/" + getPackageName() + "/files" : shown(files)));
        }

        boolean access = hasFileAccess();
        permissionState.setText(getString(access ? R.string.setup_access_done : R.string.setup_access));
        permissionButton.setEnabled(!access);

        File saves = savesDir();
        savesState.setText(saves != null
                ? getString(R.string.setup_saves_chosen, shown(saves))
                : getString(R.string.setup_saves));
        savesButton.setEnabled(access);
        savesButton.setText(saves != null ? R.string.setup_pick_other : R.string.setup_pick);

        playButton.setEnabled(ready());
    }

    private void showMessage(String text) {
        message.setText(text);
        message.setVisibility(View.VISIBLE);
    }

    private TextView text(String value, int sp) {
        TextView view = new TextView(this);
        view.setText(value);
        view.setTextSize(sp);
        view.setTextColor(Color.rgb(235, 230, 245));
        view.setGravity(Gravity.CENTER_HORIZONTAL);
        return view;
    }

    private View spaced(View view, int top) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.topMargin = top;
        params.gravity = Gravity.CENTER_HORIZONTAL;
        view.setLayoutParams(params);
        return view;
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }
}
