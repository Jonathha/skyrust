package com.amocoelhos.skyrust;

import android.content.Context;
import android.os.RemoteException;
import android.os.SystemClock;
import android.view.InputDevice;
import android.view.InputEvent;
import android.view.KeyEvent;
import android.view.MotionEvent;

import java.io.BufferedReader;
import java.io.File;
import java.io.InputStreamReader;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.TimeUnit;

/**
 * Serviço do usuário do Shizuku: roda no processo privilegiado (uid shell),
 * fora do aplicativo. Só executa primitivas pedidas pelo Rust — comando de
 * shell, captura de tela, injeção de texto e de gestos. Nenhuma decisão,
 * regra ou leitura de conteúdo mora aqui.
 *
 * Não carrega a biblioteca Rust de propósito: este processo não é o do app.
 */
public class SkyShellService extends ISkyShell.Stub {

    public SkyShellService() {
    }

    public SkyShellService(Context context) {
    }

    @Override
    public String executar(String comando) throws RemoteException {
        Process process = null;
        try {
            process = new ProcessBuilder("sh", "-c", comando)
                    .redirectErrorStream(true)
                    .start();
            StringBuilder out = new StringBuilder();
            BufferedReader reader = new BufferedReader(
                    new InputStreamReader(process.getInputStream(), StandardCharsets.UTF_8));
            Thread pump = new Thread(new Runnable() {
                @Override
                public void run() {
                    try {
                        char[] buffer = new char[8192];
                        int read;
                        while ((read = reader.read(buffer)) != -1) {
                            synchronized (out) {
                                out.append(buffer, 0, read);
                            }
                        }
                    } catch (Exception ignored) {
                    }
                }
            });
            pump.setDaemon(true);
            pump.start();
            if (!process.waitFor(25, TimeUnit.SECONDS)) {
                process.destroyForcibly();
                pump.join(2000);
                synchronized (out) {
                    return out + "\n[comando demorou demais e foi encerrado]";
                }
            }
            pump.join(2000);
            synchronized (out) {
                return out.toString();
            }
        } catch (Exception e) {
            return "[erro ao executar: " + e.getMessage() + "]";
        } finally {
            if (process != null) {
                process.destroy();
            }
        }
    }

    @Override
    public long capturarTela() throws RemoteException {
        String path = "/data/local/tmp/skyrust_screen.png";
        // Apaga antes: se a captura falhar, não devolve print velho.
        executar("rm -f " + path + "; screencap -p " + path);
        File file = new File(path);
        return file.exists() && file.length() > 0 ? file.length() : -1;
    }

    private Object cachedInputManager;
    private Method cachedInject;

    /** IInputManager do sistema, via reflexão (API oculta, acessível ao shell).
     *  Guardado em cache: um gesto injeta dezenas de eventos. */
    private synchronized Object inputManager() throws Exception {
        if (cachedInputManager != null) {
            return cachedInputManager;
        }
        Class<?> serviceManager = Class.forName("android.os.ServiceManager");
        Method getService = serviceManager.getMethod("getService", String.class);
        Object binder = getService.invoke(null, "input");
        Class<?> stub = Class.forName("android.hardware.input.IInputManager$Stub");
        Method asInterface = stub.getMethod("asInterface", android.os.IBinder.class);
        cachedInputManager = asInterface.invoke(null, binder);
        // O proxy gerado pelo AIDL é privado. O método pertence à interface pública.
        cachedInject = Class.forName("android.hardware.input.IInputManager").getMethod(
                "injectInputEvent", InputEvent.class, int.class);
        return cachedInputManager;
    }

    private boolean inject(InputEvent event) {
        try {
            Object manager = inputManager();
            // 2 = INJECT_INPUT_EVENT_MODE_WAIT_FOR_FINISH
            Object result = cachedInject.invoke(manager, event, 2);
            return Boolean.TRUE.equals(result);
        } catch (Exception e) {
            // Serviço de entrada pode ter reiniciado: limpa o cache.
            synchronized (this) {
                cachedInputManager = null;
                cachedInject = null;
            }
            return false;
        } finally {
            if (event instanceof MotionEvent) {
                ((MotionEvent) event).recycle();
            }
        }
    }

    private MotionEvent motion(long downTime, long eventTime, int action, float x, float y) {
        MotionEvent event = MotionEvent.obtain(downTime, eventTime, action, x, y, 0);
        event.setSource(InputDevice.SOURCE_TOUCHSCREEN);
        try {
            Method setDisplayId = MotionEvent.class.getMethod("setDisplayId", int.class);
            setDisplayId.invoke(event, 0);
        } catch (Exception ignored) {
        }
        return event;
    }

    @Override
    public boolean toque(float x, float y) throws RemoteException {
        long down = SystemClock.uptimeMillis();
        boolean ok = inject(motion(down, down, MotionEvent.ACTION_DOWN, x, y));
        if (!ok) {
            return false;
        }
        SystemClock.sleep(70);
        ok = inject(motion(down, SystemClock.uptimeMillis(), MotionEvent.ACTION_UP, x, y)) && ok;
        return ok;
    }

    @Override
    public boolean gesto(float x1, float y1, float x2, float y2, int duracaoMs)
            throws RemoteException {
        int duration = Math.max(80, Math.min(2000, duracaoMs));
        long down = SystemClock.uptimeMillis();
        boolean ok = inject(motion(down, down, MotionEvent.ACTION_DOWN, x1, y1));
        if (!ok) {
            return false;
        }
        // Curva leve perpendicular ao caminho, como um dedo de verdade.
        float dx = x2 - x1;
        float dy = y2 - y1;
        float bow = 0.045f;
        float cx = (x1 + x2) / 2f + dy * bow;
        float cy = (y1 + y2) / 2f - dx * bow;
        int steps = Math.max(8, duration / 16);
        for (int i = 1; i < steps; i++) {
            float t = i / (float) steps;
            float e = t * t * (3f - 2f * t);
            float x = (1 - e) * (1 - e) * x1 + 2 * (1 - e) * e * cx + e * e * x2;
            float y = (1 - e) * (1 - e) * y1 + 2 * (1 - e) * e * cy + e * e * y2;
            long target = down + (long) (duration * t);
            long wait = target - SystemClock.uptimeMillis();
            if (wait > 0) {
                SystemClock.sleep(wait);
            }
            ok = inject(motion(down, SystemClock.uptimeMillis(),
                    MotionEvent.ACTION_MOVE, x, y)) && ok;
        }
        long wait = down + duration - SystemClock.uptimeMillis();
        if (wait > 0) {
            SystemClock.sleep(wait);
        }
        ok = inject(motion(down, SystemClock.uptimeMillis(), MotionEvent.ACTION_UP, x2, y2)) && ok;
        return ok;
    }

    @Override
    public boolean injetarTexto(String texto) throws RemoteException {
        if (texto == null || texto.isEmpty()) {
            return false;
        }
        // ACTION_MULTIPLE carrega a string inteira, com acentos e emoji.
        KeyEvent event = new KeyEvent(SystemClock.uptimeMillis(), texto, -1, 0);
        return inject(event);
    }

    @Override
    public void destroy() throws RemoteException {
        System.exit(0);
    }
}
