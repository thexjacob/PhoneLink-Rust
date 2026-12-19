package com.winrust.phonelink

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.ImageFormat
import android.graphics.Rect
import android.graphics.YuvImage
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.Image
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.view.OrientationEventListener
import androidx.core.content.ContextCompat
import java.io.ByteArrayOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.atomic.AtomicBoolean

class PhoneCameraStreamer(private val ctx: Context) {
    @Volatile var isStreaming: Boolean = false
        private set
    @Volatile var useBackCamera: Boolean = true
        private set
    @Volatile var torchOn: Boolean = false
        private set
    @Volatile var autoRotationDeg: Int = 90
        private set

    private var sensorOrientation: Int = 90
    private var deviceOrientationDeg: Int = 0
    private var orientationListener: OrientationEventListener? = null
    private var targetIp: String = ""
    private var targetPort: Int = PhoneLinkService.SYNC_PORT

    private var camThread: HandlerThread? = null
    private var camHandler: Handler? = null
    private var cameraDevice: CameraDevice? = null
    private var captureSession: CameraCaptureSession? = null
    private var imageReader: ImageReader? = null
    private val uploading = AtomicBoolean(false)
    @Volatile private var lastFrameMs: Long = 0

    @SuppressLint("MissingPermission")
    fun start(ip: String, port: Int, back: Boolean = useBackCamera) {
        if (ContextCompat.checkSelfPermission(ctx, Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            return
        }
        stop()
        targetIp = ip
        targetPort = port
        useBackCamera = back
        isStreaming = true

        val thread = HandlerThread("PhoneLink-Camera").apply { start() }
        camThread = thread
        val handler = Handler(thread.looper)
        camHandler = handler

        val cm = ctx.getSystemService(CameraManager::class.java) ?: return
        val wantedFacing = if (back) CameraCharacteristics.LENS_FACING_BACK else CameraCharacteristics.LENS_FACING_FRONT
        val camId = cm.cameraIdList.firstOrNull { id ->
            cm.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING) == wantedFacing
        } ?: cm.cameraIdList.firstOrNull() ?: return

        sensorOrientation = cm.getCameraCharacteristics(camId).get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90
        updateAutoRotation()
        try {
            orientationListener?.disable()
            orientationListener = object : OrientationEventListener(ctx) {
                override fun onOrientationChanged(orientation: Int) {
                    if (orientation == ORIENTATION_UNKNOWN) return
                    val snapped = (((orientation + 45) / 90) * 90) % 360
                    if (snapped != deviceOrientationDeg) {
                        deviceOrientationDeg = snapped
                        updateAutoRotation()
                    }
                }
            }.apply { if (canDetectOrientation()) enable() }
        } catch (_: Throwable) {}

        val reader = ImageReader.newInstance(1280, 720, ImageFormat.YUV_420_888, 2)
        imageReader = reader
        reader.setOnImageAvailableListener({ ir ->
            val img = try { ir.acquireLatestImage() } catch (_: Throwable) { null } ?: return@setOnImageAvailableListener
            val now = System.currentTimeMillis()
            if (!isStreaming || now - lastFrameMs < 40 || !uploading.compareAndSet(false, true)) {
                img.close()
                return@setOnImageAvailableListener
            }
            lastFrameMs = now
            val jpeg = try { yuvToJpeg(img) } catch (_: Throwable) { null }
            img.close()
            if (jpeg != null && jpeg.isNotEmpty()) {
                val ipNow = targetIp
                val portNow = targetPort
                Thread {
                    try {
                        val keys = PairStore.sessionKeys(ctx) ?: return@Thread
                        val enc = PhoneLinkCrypto.encryptV2(keys.p2c, PairStore.nextCamSeq(), "p2c", "/camera_frame", jpeg)
                        val conn = (URL("http://$ipNow:$portNow/camera_frame?rot=$autoRotationDeg").openConnection() as HttpURLConnection).apply {
                            requestMethod = "POST"
                            doOutput = true
                            connectTimeout = 1200
                            readTimeout = 1500
                            setRequestProperty("Content-Type", "application/octet-stream")
                            setRequestProperty("X-PL-Enc", "2")
                            setFixedLengthStreamingMode(enc.size)
                        }
                        conn.outputStream.use { it.write(enc) }
                        conn.responseCode
                        conn.disconnect()
                    } catch (_: Throwable) {
                    } finally {
                        uploading.set(false)
                    }
                }.start()
            } else {
                uploading.set(false)
            }
        }, handler)

        try {
            cm.openCamera(camId, object : CameraDevice.StateCallback() {
                override fun onOpened(cam: CameraDevice) {
                    if (!isStreaming) {
                        cam.close()
                        return
                    }
                    cameraDevice = cam
                    startSession(cam, reader, handler)
                }

                override fun onDisconnected(cam: CameraDevice) {
                    stop()
                }

                override fun onError(cam: CameraDevice, error: Int) {
                    stop()
                }
            }, handler)
        } catch (_: Throwable) {
            stop()
        }
    }

    private fun startSession(cam: CameraDevice, reader: ImageReader, handler: Handler) {
        try {
            val surfaces = listOf(reader.surface)
            @Suppress("DEPRECATION")
            cam.createCaptureSession(surfaces, object : CameraCaptureSession.StateCallback() {
                override fun onConfigured(session: CameraCaptureSession) {
                    if (!isStreaming) {
                        session.close()
                        return
                    }
                    captureSession = session
                    applyRepeatingRequest()
                }

                override fun onConfigureFailed(session: CameraCaptureSession) {
                    stop()
                }
            }, handler)
        } catch (_: Throwable) {
            stop()
        }
    }

    private fun applyRepeatingRequest() {
        val cam = cameraDevice ?: return
        val session = captureSession ?: return
        val reader = imageReader ?: return
        val handler = camHandler ?: return
        try {
            val req = cam.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                addTarget(reader.surface)
                set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO)
                set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON)
                set(
                    CaptureRequest.FLASH_MODE,
                    if (torchOn && useBackCamera) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF
                )
            }
            session.setRepeatingRequest(req.build(), null, handler)
        } catch (_: Throwable) {}
    }

    fun switchCamera(ip: String, port: Int) {
        useBackCamera = !useBackCamera
        if (!useBackCamera) torchOn = false
        if (isStreaming) {
            start(ip, port, useBackCamera)
        }
    }

    fun toggleTorch() {
        if (!useBackCamera) {
            torchOn = false
            return
        }
        torchOn = !torchOn
        applyRepeatingRequest()
    }

    private fun updateAutoRotation() {
        // OrientationEventListener reports clockwise device rotation (opposite of Display.getRotation).
        autoRotationDeg = if (useBackCamera) {
            (sensorOrientation + deviceOrientationDeg) % 360
        } else {
            (sensorOrientation - deviceOrientationDeg + 360) % 360
        }
    }

    fun stop() {
        isStreaming = false
        torchOn = false
        try { orientationListener?.disable() } catch (_: Throwable) {}
        orientationListener = null
        try { captureSession?.close() } catch (_: Throwable) {}
        captureSession = null
        try { cameraDevice?.close() } catch (_: Throwable) {}
        cameraDevice = null
        try { imageReader?.close() } catch (_: Throwable) {}
        imageReader = null
        try { camThread?.quitSafely() } catch (_: Throwable) {}
        camThread = null
        camHandler = null
    }

    private fun yuvToJpeg(image: Image): ByteArray {
        val w = image.width
        val h = image.height
        val yPlane = image.planes[0]
        val uPlane = image.planes[1]
        val vPlane = image.planes[2]

        val yBuf = yPlane.buffer
        val uBuf = uPlane.buffer
        val vBuf = vPlane.buffer

        val nv21 = ByteArray(w * h * 3 / 2)
        val yRowStride = yPlane.rowStride
        var dst = 0
        for (row in 0 until h) {
            yBuf.position(row * yRowStride)
            yBuf.get(nv21, dst, w)
            dst += w
        }

        val uvRowStride = uPlane.rowStride
        val uvPixStride = uPlane.pixelStride
        val halfH = h / 2
        val halfW = w / 2
        for (row in 0 until halfH) {
            val rowOff = row * uvRowStride
            for (col in 0 until halfW) {
                val off = rowOff + col * uvPixStride
                nv21[dst++] = vBuf.get(off)
                nv21[dst++] = uBuf.get(off)
            }
        }

        val out = ByteArrayOutputStream(65536)
        YuvImage(nv21, ImageFormat.NV21, w, h, null).compressToJpeg(Rect(0, 0, w, h), 75, out)
        return out.toByteArray()
    }
}
