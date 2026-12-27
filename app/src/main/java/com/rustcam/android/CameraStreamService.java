package com.rustcam.android;

import android.Manifest;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.os.BatteryManager;
import android.graphics.ImageFormat;
import android.graphics.Rect;
import android.graphics.SurfaceTexture;
import android.graphics.YuvImage;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.os.Binder;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.util.Range;
import android.util.Size;
import android.view.Surface;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

public class CameraStreamService extends Service {
    public static final int PORT = 4747;
    private static final String CHANNEL_ID = "rustcam_stream";
    private static final int NOTIF_ID = 101;
    public static final String ACTION_STOP = "com.rustcam.android.STOP_STREAM";

    public interface Listener {
        void onStateChanged(String status, String streamInfo, boolean running);
    }

    public class LocalBinder extends Binder {
        public CameraStreamService getService() {
            return CameraStreamService.this;
        }
    }

    private final IBinder binder = new LocalBinder();
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private volatile Listener listener;

    private PowerManager.WakeLock wakeLock;
    private CameraManager cameraManager;
    private CameraDevice cameraDevice;
    private CameraCaptureSession captureSession;
    private CaptureRequest.Builder captureRequestBuilder;
    private ImageReader imageReader;
    private HandlerThread cameraThread;
    private Handler cameraHandler;

    private volatile SurfaceTexture previewTexture;
    private Surface previewSurface;

    private volatile int targetWidth = 1280;
    private volatile int targetHeight = 720;
    private volatile int targetFps = 30;
    private volatile int jpegQuality = 80;
    private volatile String cameraFacing = "back";
    private volatile boolean torchEnabled = false;

    private volatile long lastFrameSentMs = 0;
    private final AtomicBoolean encodingBusy = new AtomicBoolean(false);
    private final AtomicBoolean serverRunning = new AtomicBoolean(false);
    private volatile String lastStatus = "Waiting for PC connection...";
    private ServerSocket serverSocket;
    private final AtomicReference<DataOutputStream> clientOut = new AtomicReference<>(null);
    private final AtomicReference<Socket> clientSocket = new AtomicReference<>(null);
    private final ExecutorService senderExecutor = Executors.newSingleThreadExecutor();

    private byte[] nv21Scratch = new byte[0];
    private byte[] uRowScratch = new byte[0];
    private byte[] vRowScratch = new byte[0];

    @Override
    public void onCreate() {
        super.onCreate();
        cameraManager = (CameraManager) getSystemService(Context.CAMERA_SERVICE);
        PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
        if (pm != null) {
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "RustCam::StreamWakeLock");
        }
        createNotificationChannel();
        startCameraThread();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && ACTION_STOP.equals(intent.getAction())) {
            stopStreaming();
            stopSelf();
            return START_NOT_STICKY;
        }
        startForegroundCompat();
        startStreaming();
        return START_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return binder;
    }

    @Override
    public void onDestroy() {
        stopStreaming();
        stopCameraThread();
        super.onDestroy();
    }

    public void setListener(Listener l) {
        this.listener = l;
        notifyListener();
    }

    public void setPreviewTexture(SurfaceTexture st) {
        this.previewTexture = st;
        if (cameraHandler != null) {
            cameraHandler.post(() -> {
                if (cameraDevice != null) {
                    createCaptureSession();
                } else if (serverRunning.get()) {
                    openCamera();
                }
            });
        }
    }

    public boolean isRunning() {
        return serverRunning.get();
    }

    public void toggleCamera() {
        cameraFacing = "back".equals(cameraFacing) ? "front" : "back";
        reopenCamera();
        sendTelemetry();
        notifyListener();
    }

    public void toggleTorch() {
        torchEnabled = !torchEnabled;
        if (cameraHandler != null) {
            cameraHandler.post(this::applyTorchAndFps);
        }
        sendTelemetry();
        notifyListener();
    }

    public void startStreaming() {
        if (wakeLock != null && !wakeLock.isHeld()) {
            wakeLock.acquire();
        }
        startServer();
        if (cameraHandler != null) {
            cameraHandler.post(() -> {
                if (cameraDevice == null) {
                    openCamera();
                }
            });
        }
        notifyListener();
    }

    public void stopStreaming() {
        stopServer();
        if (cameraHandler != null) {
            cameraHandler.post(this::closeCamera);
        } else {
            closeCamera();
        }
        if (wakeLock != null && wakeLock.isHeld()) {
            wakeLock.release();
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            stopForeground(STOP_FOREGROUND_REMOVE);
        } else {
            stopForeground(true);
        }
        notifyListener();
    }

    private void createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            NotificationChannel ch = new NotificationChannel(
                    CHANNEL_ID,
                    "RustCam Streaming",
                    NotificationManager.IMPORTANCE_LOW
            );
            NotificationManager nm = getSystemService(NotificationManager.class);
            if (nm != null) {
                nm.createNotificationChannel(ch);
            }
        }
    }

    private void startForegroundCompat() {
        Intent openIntent = new Intent(this, MainActivity.class);
        PendingIntent openPi = PendingIntent.getActivity(
                this, 0, openIntent, PendingIntent.FLAG_IMMUTABLE);

        Intent stopIntent = new Intent(this, CameraStreamService.class);
        stopIntent.setAction(ACTION_STOP);
        PendingIntent stopPi = PendingIntent.getService(
                this, 1, stopIntent, PendingIntent.FLAG_IMMUTABLE);

        Notification.Builder nb = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                ? new Notification.Builder(this, CHANNEL_ID)
                : new Notification.Builder(this);

        Notification notif = nb
                .setContentTitle("RustCam active")
                .setContentText("Streaming camera on port " + PORT + " (screen-off ready)")
                .setSmallIcon(android.R.drawable.presence_video_online)
                .setContentIntent(openPi)
                .addAction(new Notification.Action.Builder(
                        null, "Stop", stopPi).build())
                .setOngoing(true)
                .build();

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA);
        } else {
            startForeground(NOTIF_ID, notif);
        }
    }

    private void startCameraThread() {
        if (cameraThread == null) {
            cameraThread = new HandlerThread("RustCamCamera");
            cameraThread.start();
            cameraHandler = new Handler(cameraThread.getLooper());
        }
    }

    private void stopCameraThread() {
        if (cameraThread != null) {
            cameraThread.quitSafely();
            try {
                cameraThread.join();
            } catch (InterruptedException ignored) {}
            cameraThread = null;
            cameraHandler = null;
        }
    }

    private String pickCameraId() throws CameraAccessException {
        int desiredLens = "front".equals(cameraFacing)
                ? CameraCharacteristics.LENS_FACING_FRONT
                : CameraCharacteristics.LENS_FACING_BACK;
        String fallback = null;
        for (String id : cameraManager.getCameraIdList()) {
            if (fallback == null) fallback = id;
            CameraCharacteristics chars = cameraManager.getCameraCharacteristics(id);
            Integer lens = chars.get(CameraCharacteristics.LENS_FACING);
            if (lens != null && lens == desiredLens) {
                return id;
            }
        }
        return fallback;
    }

    private Size chooseBestSize(Size[] sizes, int reqW, int reqH) {
        if (sizes == null || sizes.length == 0) {
            return new Size(reqW, reqH);
        }
        Size best = sizes[0];
        long bestDiff = Long.MAX_VALUE;
        for (Size s : sizes) {
            if (s.getWidth() == reqW && s.getHeight() == reqH) {
                return s;
            }
            long diff = Math.abs((long) s.getWidth() * s.getHeight() - (long) reqW * reqH)
                    + Math.abs(s.getWidth() - reqW) * 100L;
            if (diff < bestDiff) {
                bestDiff = diff;
                best = s;
            }
        }
        return best;
    }

    private void openCamera() {
        if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            setStatus("Missing CAMERA permission");
            return;
        }
        try {
            String camId = pickCameraId();
            if (camId == null) return;

            CameraCharacteristics chars = cameraManager.getCameraCharacteristics(camId);
            StreamConfigurationMap map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
            Size[] yuvSizes = map != null ? map.getOutputSizes(ImageFormat.YUV_420_888) : null;
            Size chosen = chooseBestSize(yuvSizes, targetWidth, targetHeight);
            targetWidth = chosen.getWidth();
            targetHeight = chosen.getHeight();
            notifyListener();

            if (imageReader != null) {
                imageReader.close();
            }
            imageReader = ImageReader.newInstance(targetWidth, targetHeight, ImageFormat.YUV_420_888, 3);
            imageReader.setOnImageAvailableListener(this::onImageAvailable, cameraHandler);

            cameraManager.openCamera(camId, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice camera) {
                    cameraDevice = camera;
                    createCaptureSession();
                }

                @Override
                public void onDisconnected(CameraDevice camera) {
                    camera.close();
                    cameraDevice = null;
                }

                @Override
                public void onError(CameraDevice camera, int error) {
                    camera.close();
                    cameraDevice = null;
                }
            }, cameraHandler);
        } catch (Exception e) {
            setStatus("Camera error: " + e.getMessage());
        }
    }

    private void reopenCamera() {
        if (cameraHandler != null) {
            cameraHandler.post(() -> {
                closeCamera();
                openCamera();
            });
        } else {
            closeCamera();
            openCamera();
        }
    }

    private void closeCamera() {
        if (captureSession != null) {
            captureSession.close();
            captureSession = null;
        }
        if (cameraDevice != null) {
            cameraDevice.close();
            cameraDevice = null;
        }
        if (imageReader != null) {
            imageReader.close();
            imageReader = null;
        }
        if (previewSurface != null) {
            previewSurface.release();
            previewSurface = null;
        }
    }

    private void createCaptureSession() {
        if (cameraDevice == null || imageReader == null) return;
        try {
            if (captureSession != null) {
                captureSession.close();
                captureSession = null;
            }
            if (previewSurface != null) {
                previewSurface.release();
                previewSurface = null;
            }

            List<Surface> targets = new ArrayList<>();
            Surface readerSurface = imageReader.getSurface();
            targets.add(readerSurface);

            captureRequestBuilder = cameraDevice.createCaptureRequest(CameraDevice.TEMPLATE_RECORD);
            captureRequestBuilder.addTarget(readerSurface);

            SurfaceTexture st = previewTexture;
            if (st != null) {
                st.setDefaultBufferSize(targetWidth, targetHeight);
                previewSurface = new Surface(st);
                targets.add(previewSurface);
                captureRequestBuilder.addTarget(previewSurface);
            }

            configureRequestBuilder(captureRequestBuilder);

            cameraDevice.createCaptureSession(
                    targets,
                    new CameraCaptureSession.StateCallback() {
                        @Override
                        public void onConfigured(CameraCaptureSession session) {
                            if (cameraDevice == null) return;
                            captureSession = session;
                            try {
                                session.setRepeatingRequest(captureRequestBuilder.build(), null, cameraHandler);
                            } catch (CameraAccessException ignored) {}
                        }

                        @Override
                        public void onConfigureFailed(CameraCaptureSession session) {
                            setStatus("Camera session configuration failed");
                        }
                    },
                    cameraHandler
            );
        } catch (Exception e) {
            setStatus("Session error: " + e.getMessage());
        }
    }

    private void configureRequestBuilder(CaptureRequest.Builder builder) {
        builder.set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO);
        builder.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO);
        builder.set(CaptureRequest.FLASH_MODE,
                torchEnabled ? CaptureRequest.FLASH_MODE_TORCH : CaptureRequest.FLASH_MODE_OFF);
        try {
            CameraCharacteristics chars = cameraManager.getCameraCharacteristics(cameraDevice.getId());
            Range<Integer>[] ranges = chars.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES);
            if (ranges != null && ranges.length > 0) {
                Range<Integer> best = ranges[0];
                int bestDist = Integer.MAX_VALUE;
                for (Range<Integer> r : ranges) {
                    int dist = Math.abs(r.getUpper() - targetFps) + Math.abs(r.getLower() - targetFps);
                    if (dist < bestDist) {
                        bestDist = dist;
                        best = r;
                    }
                }
                builder.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, best);
            }
        } catch (Exception ignored) {}
    }

    private void applyTorchAndFps() {
        if (captureSession == null || captureRequestBuilder == null || cameraDevice == null) return;
        try {
            configureRequestBuilder(captureRequestBuilder);
            captureSession.setRepeatingRequest(captureRequestBuilder.build(), null, cameraHandler);
        } catch (Exception ignored) {}
    }

    private void triggerAutofocus() {
        if (captureSession == null || captureRequestBuilder == null || cameraDevice == null) return;
        try {
            captureRequestBuilder.set(CaptureRequest.CONTROL_AF_TRIGGER, CaptureRequest.CONTROL_AF_TRIGGER_START);
            captureSession.capture(captureRequestBuilder.build(), null, cameraHandler);
            captureRequestBuilder.set(CaptureRequest.CONTROL_AF_TRIGGER, CaptureRequest.CONTROL_AF_TRIGGER_IDLE);
        } catch (Exception ignored) {}
    }

    private void onImageAvailable(ImageReader reader) {
        Image image;
        try {
            image = reader.acquireLatestImage();
        } catch (IllegalStateException ignored) {
            return;
        }
        if (image == null) return;

        if (reader != imageReader) {
            image.close();
            return;
        }

        DataOutputStream out = clientOut.get();
        if (out == null) {
            image.close();
            return;
        }

        long now = System.currentTimeMillis();
        long minIntervalMs = 1000L / Math.max(1, targetFps);
        if (now - lastFrameSentMs < minIntervalMs - 2 || !encodingBusy.compareAndSet(false, true)) {
            image.close();
            return;
        }
        lastFrameSentMs = now;

        try {
            final byte[] nv21;
            final int w;
            final int h;
            try {
                nv21 = yuv420ToNv21(image);
                w = image.getWidth();
                h = image.getHeight();
            } catch (IllegalStateException ignored) {
                encodingBusy.set(false);
                return;
            } finally {
                try {
                    image.close();
                } catch (Exception ignored) {}
            }

            final int quality = jpegQuality;
            final long frameTs = now;
            senderExecutor.execute(() -> {
                try {
                    YuvImage yuvImage = new YuvImage(nv21, ImageFormat.NV21, w, h, null);
                    ByteArrayOutputStream baos = new ByteArrayOutputStream(w * h / 4);
                    yuvImage.compressToJpeg(new Rect(0, 0, w, h), quality, baos);
                    byte[] jpeg = baos.toByteArray();
                    Protocol.writePacket(out, Protocol.MSG_VIDEO_FRAME, frameTs, jpeg);
                } catch (IOException e) {
                    closeClient();
                } finally {
                    encodingBusy.set(false);
                }
            });
        } catch (Exception e) {
            encodingBusy.set(false);
        }
    }

    private byte[] yuv420ToNv21(Image image) {
        int w = image.getWidth();
        int h = image.getHeight();
        int ySize = w * h;
        int uvSize = w * h / 2;
        if (nv21Scratch.length != ySize + uvSize) {
            nv21Scratch = new byte[ySize + uvSize];
        }

        Image.Plane[] planes = image.getPlanes();
        ByteBuffer yBuf = planes[0].getBuffer();
        ByteBuffer uBuf = planes[1].getBuffer();
        ByteBuffer vBuf = planes[2].getBuffer();

        int yRowStride = planes[0].getRowStride();
        if (yRowStride == w) {
            yBuf.position(0);
            yBuf.get(nv21Scratch, 0, ySize);
        } else {
            for (int row = 0; row < h; row++) {
                yBuf.position(row * yRowStride);
                yBuf.get(nv21Scratch, row * w, w);
            }
        }

        int uRowStride = planes[1].getRowStride();
        int uPixelStride = planes[1].getPixelStride();
        int vRowStride = planes[2].getRowStride();
        int vPixelStride = planes[2].getPixelStride();
        int halfH = h / 2;
        int halfW = w / 2;

        if (vPixelStride == 2 && uPixelStride == 2 && vRowStride == uRowStride) {
            if (vRowStride == w) {
                vBuf.position(0);
                int avail = Math.min(uvSize, vBuf.remaining());
                vBuf.get(nv21Scratch, ySize, avail);
                if (avail < uvSize) {
                    uBuf.position(Math.max(0, uBuf.limit() - 1));
                    if (uBuf.hasRemaining()) {
                        nv21Scratch[ySize + uvSize - 1] = uBuf.get();
                    }
                }
            } else {
                for (int row = 0; row < halfH; row++) {
                    vBuf.position(row * vRowStride);
                    int toRead = Math.min(w, vBuf.remaining());
                    vBuf.get(nv21Scratch, ySize + row * w, toRead);
                }
            }
            return nv21Scratch;
        }

        if (uRowScratch.length < uRowStride) uRowScratch = new byte[uRowStride];
        if (vRowScratch.length < vRowStride) vRowScratch = new byte[vRowStride];
        int pos = ySize;
        for (int row = 0; row < halfH; row++) {
            vBuf.position(row * vRowStride);
            vBuf.get(vRowScratch, 0, Math.min(vRowStride, vBuf.remaining()));
            uBuf.position(row * uRowStride);
            uBuf.get(uRowScratch, 0, Math.min(uRowStride, uBuf.remaining()));
            for (int col = 0; col < halfW; col++) {
                nv21Scratch[pos++] = vRowScratch[col * vPixelStride];
                nv21Scratch[pos++] = uRowScratch[col * uPixelStride];
            }
        }
        return nv21Scratch;
    }

    private void startServer() {
        if (serverRunning.getAndSet(true)) return;
        setStatus("Listening on port " + PORT + " (screen-off ready)");

        new Thread(() -> {
            try {
                serverSocket = new ServerSocket(PORT);
                while (serverRunning.get()) {
                    Socket sock = serverSocket.accept();
                    sock.setTcpNoDelay(true);
                    sock.setSendBufferSize(256 * 1024);
                    closeClient();
                    clientSocket.set(sock);
                    DataOutputStream out = new DataOutputStream(new BufferedOutputStream(sock.getOutputStream()));
                    clientOut.set(out);
                    setStatus("Connected: " + sock.getInetAddress().getHostAddress());
                    sendTelemetry();
                    readClientLoop(sock);
                }
            } catch (IOException e) {
                if (serverRunning.get()) {
                    setStatus("Server error: " + e.getMessage());
                }
            }
        }, "RustCamServer").start();
    }

    private void readClientLoop(Socket sock) {
        try {
            DataInputStream in = new DataInputStream(new BufferedInputStream(sock.getInputStream()));
            while (serverRunning.get() && !sock.isClosed()) {
                Protocol.Packet pkt = Protocol.readPacket(in);
                if (pkt.msgType == Protocol.MSG_PING) {
                    DataOutputStream out = clientOut.get();
                    if (out != null) {
                        Protocol.writePacket(out, Protocol.MSG_PONG, pkt.timestamp, pkt.payload);
                    }
                    sendTelemetry();
                } else if (pkt.msgType == Protocol.MSG_SET_CONFIG) {
                    String jsonStr = new String(pkt.payload, StandardCharsets.UTF_8);
                    applyRemoteConfig(jsonStr);
                }
            }
        } catch (Exception ignored) {
        } finally {
            closeClient();
            if (serverRunning.get()) {
                setStatus("Waiting for PC connection...");
            }
        }
    }

    private void applyRemoteConfig(String jsonStr) {
        try {
            JSONObject obj = new JSONObject(jsonStr);
            int newW = obj.optInt("width", targetWidth);
            int newH = obj.optInt("height", targetHeight);
            int newFps = obj.optInt("fps", targetFps);
            int newQ = obj.optInt("quality", jpegQuality);
            String newCam = obj.optString("camera", cameraFacing);
            boolean newTorch = obj.optBoolean("torch", torchEnabled);
            boolean autofocus = obj.optBoolean("autofocus", false);

            boolean needReopen = (newW != targetWidth || newH != targetHeight || !newCam.equals(cameraFacing));
            boolean needParams = (newFps != targetFps || newTorch != torchEnabled);

            targetWidth = newW;
            targetHeight = newH;
            targetFps = Math.max(1, Math.min(60, newFps));
            jpegQuality = Math.max(10, Math.min(100, newQ));
            cameraFacing = newCam;
            torchEnabled = newTorch;

            if (needReopen) {
                reopenCamera();
            } else if (needParams && cameraHandler != null) {
                cameraHandler.post(this::applyTorchAndFps);
            }
            if (autofocus && cameraHandler != null) {
                cameraHandler.post(this::triggerAutofocus);
            }
            notifyListener();
            sendTelemetry();
        } catch (Exception ignored) {}
    }

    private void sendTelemetry() {
        DataOutputStream out = clientOut.get();
        if (out == null) return;
        new Thread(() -> {
            try {
                JSONObject obj = new JSONObject();
                obj.put("device", Build.MANUFACTURER + " " + Build.MODEL);
                obj.put("width", targetWidth);
                obj.put("height", targetHeight);
                obj.put("fps", targetFps);
                obj.put("quality", jpegQuality);
                obj.put("camera", cameraFacing);
                obj.put("torch", torchEnabled);
                Intent batteryStatus = registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
                int batteryPct = -1;
                boolean charging = false;
                if (batteryStatus != null) {
                    int level = batteryStatus.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
                    int scale = batteryStatus.getIntExtra(BatteryManager.EXTRA_SCALE, -1);
                    if (level >= 0 && scale > 0) {
                        batteryPct = (level * 100) / scale;
                    }
                    int status = batteryStatus.getIntExtra(BatteryManager.EXTRA_STATUS, -1);
                    charging = (status == BatteryManager.BATTERY_STATUS_CHARGING
                            || status == BatteryManager.BATTERY_STATUS_FULL);
                }
                obj.put("battery", batteryPct);
                obj.put("charging", charging);
                obj.put("supported_resolutions", new JSONArray(Arrays.asList("640x480", "1280x720", "1920x1080")));
                byte[] data = obj.toString().getBytes(StandardCharsets.UTF_8);
                Protocol.writePacket(out, Protocol.MSG_TELEMETRY, System.currentTimeMillis(), data);
            } catch (Exception ignored) {}
        }).start();
    }

    private void closeClient() {
        clientOut.set(null);
        Socket s = clientSocket.getAndSet(null);
        if (s != null) {
            try {
                s.close();
            } catch (IOException ignored) {}
        }
    }

    private void stopServer() {
        serverRunning.set(false);
        closeClient();
        if (serverSocket != null) {
            try {
                serverSocket.close();
            } catch (IOException ignored) {}
            serverSocket = null;
        }
        setStatus("Server stopped");
    }

    private void setStatus(String text) {
        lastStatus = text;
        notifyListener();
    }

    private void notifyListener() {
        Listener l = this.listener;
        if (l == null) return;
        String info = targetWidth + "x" + targetHeight + " @ " + targetFps + " FPS | Q" + jpegQuality + " | " + cameraFacing;
        mainHandler.post(() -> l.onStateChanged(lastStatus, info, serverRunning.get()));
    }
}
