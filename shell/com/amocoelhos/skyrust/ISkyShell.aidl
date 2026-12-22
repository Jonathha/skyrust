package com.amocoelhos.skyrust;

/**
 * Primitivas executadas no processo privilegiado do Shizuku (uid shell).
 * Nenhuma decisão mora aqui: o Rust pede, isto executa e devolve o resultado.
 */
interface ISkyShell {
    /** Roda um comando de shell e devolve a saída (stdout + stderr). */
    String executar(String comando) = 1;

    /** Captura a tela em PNG para /data/local/tmp/skyrust_screen.png e devolve o tamanho em bytes. */
    long capturarTela() = 2;

    /** Injeta um texto inteiro (acentos e emoji) no campo focado. */
    boolean injetarTexto(String texto) = 3;

    /** Gesto de deslize com curva leve e duração natural. */
    boolean gesto(float x1, float y1, float x2, float y2, int duracaoMs) = 4;

    /** Toque simples na coordenada. */
    boolean toque(float x, float y) = 5;

    /** Exigência do Shizuku para encerrar o processo do serviço. */
    void destroy() = 16777114;
}
