package com.rustcam.android;

import android.Manifest;
import android.app.Activity;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.content.pm.PackageManager;
import android.graphics.SurfaceTexture;
import android.os.Build;
import android.os.Bundle;
import android.os.IBinder;
import android.view.TextureView;
import android.widget.Button;
import android.widget.TextView;
import android.widget.Toast;

import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

public class MainActivity extends Activity implements CameraStreamService.Listener {
    private static final int REQ_PERMISSIONS = 1001;

    private TextureView textureView;
    private TextView tvNetworkInfo;
    private TextView tvStatus;
    private TextView tvStreamInfo;
    private Button btnToggleServer;
    private Button btnSwitchCam;
    private Button btnTorch;

    private CameraStreamService streamService;
    private boolean bound = false;

    private final ServiceConnection serviceConnection = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName name, IBinder service) {
            CameraStreamService.LocalBinder binder = (CameraStreamService.LocalBinder) service;
            streamService = binder.getService();
            bound = true;
            streamService.setListener(MainActivity.this);
            if (textureView.isAvailable()) {
                streamService.setPreviewTexture(textureView.getSurfaceTexture());
            }
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            bound = false;
            streamService = null;
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.activity_main);

        textureView = findViewById(R.id.textureView);
        tvNetworkInfo = findViewById(R.id.tvNetworkInfo);
        tvStatus = findViewById(R.id.tvStatus);
        tvStreamInfo = findViewById(R.id.tvStreamInfo);
        btnToggleServer = findViewById(R.id.btnToggleServer);
        btnSwitchCam = findViewById(R.id.btnSwitchCam);
        btnTorch = findViewById(R.id.btnTorch);

        updateNetworkText();

        btnToggleServer.setOnClickListener(v -> {
            if (!bound || streamService == null) return;
            if (streamService.isRunning()) {
                streamService.stopStreaming();
            } else {
                startAndBindStreamService();
                streamService.startStreaming();
            }
        });

        btnSwitchCam.setOnClickListener(v -> {
            if (bound && streamService != null) {
                streamService.toggleCamera();
            }
        });

        btnTorch.setOnClickListener(v -> {
            if (bound && streamService != null) {
                streamService.toggleTorch();
            }
        });

        textureView.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
            @Override
            public void onSurfaceTextureAvailable(SurfaceTexture surface, int width, int height) {
                if (bound && streamService != null) {
                    streamService.setPreviewTexture(surface);
                }
            }

            @Override
            public void onSurfaceTextureSizeChanged(SurfaceTexture surface, int width, int height) {}

            @Override
            public boolean onSurfaceTextureDestroyed(SurfaceTexture surface) {
                if (bound && streamService != null) {
                    streamService.setPreviewTexture(null);
                }
                return true;
            }

            @Override
            public void onSurfaceTextureUpdated(SurfaceTexture surface) {}
        });

        ensurePermissionsAndStart();
    }

    @Override
    protected void onStart() {
        super.onStart();
        Intent intent = new Intent(this, CameraStreamService.class);
        bindService(intent, serviceConnection, Context.BIND_AUTO_CREATE);
    }

    @Override
    protected void onStop() {
        if (bound) {
            if (streamService != null) {
                streamService.setPreviewTexture(null);
                streamService.setListener(null);
            }
            unbindService(serviceConnection);
            bound = false;
        }
        super.onStop();
    }

    private void ensurePermissionsAndStart() {
        List<String> needed = new ArrayList<>();
        if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.CAMERA);
        }
        if (Build.VERSION.SDK_INT >= 33 &&
                checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.POST_NOTIFICATIONS);
        }
        if (needed.isEmpty()) {
            startAndBindStreamService();
        } else {
            requestPermissions(needed.toArray(new String[0]), REQ_PERMISSIONS);
        }
    }

    private void startAndBindStreamService() {
        Intent intent = new Intent(this, CameraStreamService.class);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            startForegroundService(intent);
        } else {
            startService(intent);
        }
        if (!bound) {
            bindService(intent, serviceConnection, Context.BIND_AUTO_CREATE);
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        if (requestCode == REQ_PERMISSIONS) {
            if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                startAndBindStreamService();
            } else {
                Toast.makeText(this, "Camera permission is required", Toast.LENGTH_LONG).show();
            }
        }
    }

    @Override
    public void onStateChanged(String status, String streamInfo, boolean running) {
        tvStatus.setText(status);
        tvStreamInfo.setText(streamInfo);
        btnToggleServer.setText(running ? "Stop Server" : "Start Server");
    }

    private void updateNetworkText() {
        List<String> ips = new ArrayList<>();
        try {
            for (NetworkInterface nif : Collections.list(NetworkInterface.getNetworkInterfaces())) {
                if (!nif.isUp() || nif.isLoopback()) continue;
                for (InetAddress addr : Collections.list(nif.getInetAddresses())) {
                    if (addr instanceof Inet4Address && !addr.isLoopbackAddress()) {
                        ips.add(addr.getHostAddress());
                    }
                }
            }
        } catch (Exception ignored) {}
        String ipStr = ips.isEmpty() ? "No Wi-Fi (use USB ADB)" : String.join(", ", ips);
        tvNetworkInfo.setText("IP: " + ipStr + " | Port: " + CameraStreamService.PORT);
    }
}
