# Checklist de salida de beta

Lo recorre el propietario en su escritorio sobre cada candidata (AppImage).
Criterio y congelación: [ADR-0002, enmienda 2026-12-02](adr/0002-alcance-beta.md).
Cómo ejecutar cada punto (precondiciones, pasos, evidencia automática y qué
hacer si falla): [CHECKLIST_SALIDA_BETA_GUIA.md](CHECKLIST_SALIDA_BETA_GUIA.md).
Un punto que falla y rompe el recorrido es un bloqueante del milestone «Beta
exit»; cualquier otra observación se anota como issue `post-beta` y no frena la
candidata.

Anota la candidata (commit o nombre del AppImage) y la fecha.

## 1. Conectar las cuentas
- [ ] Spotify: conectar; la tarjeta queda «Connected».
- [ ] Qobuz: conectar; la tarjeta queda «Connected» y su suscripción se ve tal cual.
- [ ] Tidal: conectar (navegador del sistema y pegar la dirección final); «Connected».
- [ ] Desconectar y volver a conectar una cuenta: los botones responden («Working…»).

## 2. Sincronizar la biblioteca
- [ ] Sync de cada cuenta termina sin error y los contadores suben.
- [ ] Cerrar y abrir la app: los contadores se conservan.

## 3. Explorar la biblioteca
- [ ] Library muestra filas en pocos segundos.
- [ ] El scroll pasa de la pista 100 y llega al final.
- [ ] Filtrar por texto y abrir Albums y Artists funciona.

## 4. Descargar en la mejor calidad
- [ ] Una pista Hi-Res de Tidal baja en FLAC 24 bits.
- [ ] Una pista de calidad CD de Tidal baja en FLAC 16 bits (no AAC).
- [ ] Una pista de Qobuz baja en la calidad de la suscripción o se informa por qué no.
- [ ] Las activas nunca superan los hilos elegidos y no quedan filas fantasma.
- [ ] El fichero está en la carpeta de descargas con portada y etiquetas.

## 5. Reproducir
- [ ] Reproducir una pista descargada; pausa, siguiente y anterior.
- [ ] La cola avanza sola al terminar una pista.
- [ ] Teclas multimedia o el applet de MPRIS controlan la reproducción.

## 6. Arrancar y cerrar sin perder nada
- [ ] Arrancar tras una actualización: avisa si migra y no se queda muda.
- [ ] Cerrar con descargas en curso y volver a abrir: la cola se recupera.
- [ ] Una segunda instancia no abre el mismo perfil.
