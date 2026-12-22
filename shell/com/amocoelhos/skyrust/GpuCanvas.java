package com.amocoelhos.skyrust;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RadialGradient;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.view.Surface;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;

/** Executa a lista de src/ui/gpu.rs na Surface da NativeActivity. */
public final class GpuCanvas {
    private static Typeface regular, semibold;

    public static boolean draw(Context context, Surface surface, ByteBuffer data, int w, int h) {
        if (!surface.isValid()) return false;
        if (semibold == null) {
            regular = Typeface.createFromAsset(context.getAssets(), "fonts/NotoSans-Regular.ttf");
            semibold = Typeface.createFromAsset(context.getAssets(), "fonts/NotoSans-SemiBold.ttf");
        }
        Canvas canvas = surface.lockHardwareCanvas();
        try {
            if (!canvas.isHardwareAccelerated()) return false;
            canvas.scale((float) canvas.getWidth() / w, (float) canvas.getHeight() / h);
            data.order(ByteOrder.LITTLE_ENDIAN);
            Paint paint = new Paint();
            while (data.hasRemaining()) {
                int kind = data.get();
                paint.reset();
                paint.setAntiAlias(true);
                paint.setColor(data.getInt());
                canvas.save();
                canvas.translate(data.getFloat(), 0);
                if (data.get() != 0) {
                    canvas.clipRect(data.getFloat(), data.getFloat(), data.getFloat(), data.getFloat());
                }
                primitive(canvas, paint, data, kind);
                canvas.restore();
            }
            return true;
        } finally {
            surface.unlockCanvasAndPost(canvas);
        }
    }

    private static void stroke(Paint p, float width) {
        p.setStyle(Paint.Style.STROKE);
        p.setStrokeCap(Paint.Cap.ROUND);
        p.setStrokeWidth(width);
    }

    private static void primitive(Canvas c, Paint p, ByteBuffer b, int kind) {
        float x = b.getFloat(), y = b.getFloat();
        switch (kind) {
            case 1:
            case 2: {
                float right = b.getFloat(), bottom = b.getFloat(), radius = b.getFloat();
                if (kind == 1) {
                    float width = b.getFloat();
                    if (width > 0) {
                        stroke(p, width);
                        x += width / 2;
                        y += width / 2;
                        right -= width / 2;
                        bottom -= width / 2;
                        radius = Math.max(0, radius - width / 2);
                    }
                } else {
                    int[] colors = {b.getInt(), b.getInt(), b.getInt()};
                    p.setShader(new LinearGradient(x, y, right, y, colors, null, Shader.TileMode.CLAMP));
                }
                c.drawRoundRect(x, y, right, bottom, radius, radius, p);
                break;
            }
            case 3:
                c.drawCircle(x, y, b.getFloat(), p);
                break;
            case 4: {
                float radius = b.getFloat();
                int color = p.getColor();
                p.setColor(0xffffffff);
                p.setShader(new RadialGradient(x, y, radius, color, color & 0xffffff, Shader.TileMode.CLAMP));
                c.drawCircle(x, y, radius, p);
                break;
            }
            case 5: {
                float right = b.getFloat(), bottom = b.getFloat();
                stroke(p, b.getFloat());
                c.drawArc(x, y, right, bottom, b.getFloat(), b.getFloat(), false, p);
                break;
            }
            case 6: {
                float endX = b.getFloat(), endY = b.getFloat();
                stroke(p, b.getFloat());
                c.drawLine(x, y, endX, endY, p);
                break;
            }
            case 7: {
                Path path = new Path();
                path.moveTo(x, y);
                path.lineTo(b.getFloat(), b.getFloat());
                path.lineTo(b.getFloat(), b.getFloat());
                path.close();
                c.drawPath(path, p);
                break;
            }
            case 8: {
                p.setTextSize(b.getFloat());
                p.setTypeface(b.get() != 0 ? semibold : regular);
                p.setSubpixelText(true);
                byte[] text = new byte[b.getInt()];
                b.get(text);
                c.drawText(new String(text, StandardCharsets.UTF_8), x, y, p);
                break;
            }
            case 9:
                p.setShader(new LinearGradient(0, 0, 0, y, p.getColor(), b.getInt(), Shader.TileMode.CLAMP));
                c.drawRect(0, 0, x, y, p);
                break;
            case 10: {
                float r = b.getFloat();
                p.setShader(new LinearGradient(x-r, y-r, x+r, y+r, p.getColor(), b.getInt(), Shader.TileMode.CLAMP));
                c.drawCircle(x, y, r, p);
                break;
            }
            default:
                throw new IllegalArgumentException("Comando de desenho inválido: " + kind);
        }
    }
}
