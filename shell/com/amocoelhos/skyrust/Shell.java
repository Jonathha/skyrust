package com.amocoelhos.skyrust;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.ComponentName;
import android.content.Intent;
import android.content.ServiceConnection;
import android.content.pm.ServiceInfo;
import android.os.IBinder;

import rikka.shizuku.Shizuku;

/**
 * Casca mínima exigida pelo Android.
 *
 * O Android exige que o serviço em primeiro plano seja uma subclasse e que
 * os ouvintes do Shizuku sejam objetos Java. Estas classes não têm lógica
 * de produto: só entregam eventos e resultados para o Rust via JNI.
 * Interface, voz, rede, leitura da tela e todas as decisões vivem no Rust.
 * O controle do celular é feito pelo Shizuku (ver SkyShellService), sem
 * serviço de acessibilidade.
 */
public final class Shell {
    static {
        System.loadLibrary("skyrust");
    }

    private Shell() {
    }

    private static native void nativeShizukuBinder(boolean alive);

    private static native void nativeShizukuPermission(int requestCode, int grantResult);

    private static boolean listenersRegistered = false;

    /** Registra os ouvintes do Shizuku uma única vez. Chamado pelo Rust. */
    public static synchronized void registerShizukuListeners() {
        if (listenersRegistered) {
            return;
        }
        listenersRegistered = true;
        Shizuku.addBinderReceivedListenerSticky(new Shizuku.OnBinderReceivedListener() {
            @Override
            public void onBinderReceived() {
                nativeShizukuBinder(true);
            }
        });
        Shizuku.addBinderDeadListener(new Shizuku.OnBinderDeadListener() {
            @Override
            public void onBinderDead() {
                nativeShizukuBinder(false);
            }
        });
        Shizuku.addRequestPermissionResultListener(
                new Shizuku.OnRequestPermissionResultListener() {
                    @Override
                    public void onRequestPermissionResult(int requestCode, int grantResult) {
                        nativeShizukuPermission(requestCode, grantResult);
                    }
                });
    }

    /** Conexão com o serviço privilegiado; repassa o binder ao Rust. */
    public static class SkyConnection implements ServiceConnection {
        static {
            // Classe interna não inicializa a externa: sem isto, o método
            // nativo pode não achar a biblioteca e derrubar o app.
            System.loadLibrary("skyrust");
        }

        private native void nativeShellConnected(IBinder binder);

        private native void nativeShellDisconnected();

        @Override
        public void onServiceConnected(ComponentName name, IBinder service) {
            nativeShellConnected(service);
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            nativeShellDisconnected();
        }
    }

    /** Serviço em primeiro plano para o microfone seguir ouvindo em outro app. */
    public static class MicService extends Service {
        static {
            System.loadLibrary("skyrust");
        }

        public static final String ACTION_STOP = "com.amocoelhos.skyrust.STOP";

        private native void nativeStopRequested();

        @Override
        public void onCreate() {
            super.onCreate();
            NotificationManager manager = getSystemService(NotificationManager.class);
            NotificationChannel channel = new NotificationChannel(
                    "skyrust-ouvindo", "SkyRust ouvindo", NotificationManager.IMPORTANCE_LOW);
            channel.setDescription("Mostra quando o SkyRust está ouvindo você");
            manager.createNotificationChannel(channel);

            Intent open = getPackageManager().getLaunchIntentForPackage(getPackageName());
            PendingIntent openPending = PendingIntent.getActivity(
                    this, 0, open, PendingIntent.FLAG_IMMUTABLE);
            Intent stop = new Intent(this, MicService.class).setAction(ACTION_STOP);
            PendingIntent stopPending = PendingIntent.getService(
                    this, 1, stop, PendingIntent.FLAG_IMMUTABLE);

            int icon = getResources().getIdentifier("ic_stat_orb", "drawable", getPackageName());
            if (icon == 0) icon = android.R.drawable.stat_sys_speakerphone;

            Notification notification = new Notification.Builder(this, "skyrust-ouvindo")
                    .setContentTitle("SkyRust")
                    .setContentText("Ouvindo você")
                    .setSmallIcon(icon)
                    .setContentIntent(openPending)
                    .setOngoing(true)
                    .addAction(new Notification.Action.Builder(null, "Parar", stopPending).build())
                    .build();
            try {
                startForeground(42, notification,
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE);
            } catch (Exception e) {
                // Sem permissão de microfone o Android recusa o serviço;
                // encerrar limpo em vez de derrubar o processo.
                stopSelf();
            }
        }

        @Override
        public int onStartCommand(Intent intent, int flags, int startId) {
            if (intent != null && ACTION_STOP.equals(intent.getAction())) {
                nativeStopRequested();
                stopForeground(STOP_FOREGROUND_REMOVE);
                stopSelf();
            }
            return START_NOT_STICKY;
        }

        @Override
        public IBinder onBind(Intent intent) {
            return null;
        }
    }
}
