package com.rustcam.android;

import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;

public final class Protocol {
    public static final byte[] MAGIC = new byte[]{'R', 'C', 'A', 'M'};
    public static final byte MSG_VIDEO_FRAME = 0x01;
    public static final byte MSG_SET_CONFIG = 0x02;
    public static final byte MSG_TELEMETRY = 0x03;
    public static final byte MSG_PING = 0x04;
    public static final byte MSG_PONG = 0x05;

    public static final class Packet {
        public final byte msgType;
        public final long timestamp;
        public final byte[] payload;

        public Packet(byte msgType, long timestamp, byte[] payload) {
            this.msgType = msgType;
            this.timestamp = timestamp;
            this.payload = payload;
        }
    }

    public static void writePacket(DataOutputStream out, byte msgType, long timestamp, byte[] payload) throws IOException {
        byte[] header = new byte[17];
        System.arraycopy(MAGIC, 0, header, 0, 4);
        header[4] = msgType;
        ByteBuffer bb = ByteBuffer.wrap(header).order(ByteOrder.BIG_ENDIAN);
        bb.putInt(5, payload.length);
        bb.putLong(9, timestamp);
        synchronized (out) {
            out.write(header);
            if (payload.length > 0) {
                out.write(payload);
            }
            out.flush();
        }
    }

    public static Packet readPacket(DataInputStream in) throws IOException {
        byte[] header = new byte[17];
        in.readFully(header);
        if (header[0] != 'R' || header[1] != 'C' || header[2] != 'A' || header[3] != 'M') {
            throw new IOException("Invalid RCAM magic");
        }
        byte msgType = header[4];
        ByteBuffer bb = ByteBuffer.wrap(header).order(ByteOrder.BIG_ENDIAN);
        int length = bb.getInt(5);
        long timestamp = bb.getLong(9);
        if (length < 0 || length > 16 * 1024 * 1024) {
            throw new IOException("Invalid packet length: " + length);
        }
        byte[] payload = new byte[length];
        if (length > 0) {
            in.readFully(payload);
        }
        return new Packet(msgType, timestamp, payload);
    }
}
