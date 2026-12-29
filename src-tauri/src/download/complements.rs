//! DLX-02 (#43): portada y letra se piden mientras llega el audio.
//!
//! Con la edición ya fijada, portada y letra no dependen de los bytes del audio.
//! [`Complements`] las pide a la vez que la transferencia y deja el resultado en
//! las cachés que ya usan sus etapas (`cover_art` y la identidad de letra). Las
//! etapas siguen en su orden y con sus errores: si algo no llegó, lo piden ellas
//! como siempre.
//!
//! No lanza tareas: todo corre dentro de la descarga, así que un fallo del audio
//! o una cancelación lo sueltan al instante.

use std::future::Future;
use std::pin::Pin;

use tokio_util::sync::CancellationToken;

use super::cover_art::{fetch_first_cover, CoverIdentity};
use super::lyrics::{LyricsPipelineService, ReleaseHints};

/// Portada estática de la edición que se descarga.
pub struct CoverRequest {
    pub candidates: Vec<String>,
    /// Sin identidad la portada no se guarda en caché y pedirla antes no sirve.
    pub identity: Option<CoverIdentity>,
}

/// La misma búsqueda que hará la etapa de letras.
pub struct LyricsRequest {
    pub service: LyricsPipelineService,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub isrc: Option<String>,
    pub duration_secs: f64,
}

pub struct Complements<'a> {
    pending: Option<Pin<Box<dyn Future<Output = ()> + Send + 'a>>>,
}

impl<'a> Complements<'a> {
    pub fn none() -> Self {
        Self { pending: None }
    }

    pub fn new(
        client: &'a reqwest::Client,
        cover: CoverRequest,
        lyrics: Option<LyricsRequest>,
        cancel_token: Option<&'a CancellationToken>,
    ) -> Self {
        Self::from_futures(
            async move {
                if cover.identity.is_some() {
                    // El fallo lo cuenta la etapa de portada, que la vuelve a pedir.
                    let _ = fetch_first_cover(
                        client,
                        &cover.candidates,
                        cover.identity.as_ref(),
                        cancel_token,
                    )
                    .await;
                }
            },
            async move {
                if let Some(lyrics) = lyrics {
                    let _ = lyrics
                        .service
                        .resolve_lyrics_and_sidecar(
                            &lyrics.artist,
                            &lyrics.title,
                            ReleaseHints::new(Some(&lyrics.album), lyrics.isrc.as_deref()),
                            lyrics.duration_secs,
                        )
                        .await;
                }
            },
        )
    }

    fn from_futures(
        cover: impl Future<Output = ()> + Send + 'a,
        lyrics: impl Future<Output = ()> + Send + 'a,
    ) -> Self {
        Self {
            pending: Some(Box::pin(async move {
                tokio::join!(cover, lyrics);
            })),
        }
    }

    /// Corre `transfer` hasta el final avanzando a la vez portada y letra.
    pub async fn during<T>(&mut self, transfer: impl Future<Output = T>) -> T {
        tokio::pin!(transfer);
        if let Some(pending) = self.pending.as_mut() {
            tokio::select! {
                biased;
                done = &mut transfer => return done,
                () = pending => {}
            }
            self.pending = None;
        }
        transfer.await
    }

    /// Espera lo que falte tras el audio; una cancelación lo abandona.
    pub async fn finish(self, cancel_token: Option<&CancellationToken>) {
        let Some(pending) = self.pending else {
            return;
        };
        match cancel_token {
            Some(token) => {
                tokio::select! {
                    () = token.cancelled() => {}
                    () = pending => {}
                }
            }
            None => pending.await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot;

    /// Avisa cuando se suelta, haya terminado o no.
    struct Dropped(Option<oneshot::Sender<()>>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            let _ = self.0.take().map(|sender| sender.send(()));
        }
    }

    /// Una letra que no contesta nunca y el aviso de que se soltó.
    fn endless_lyrics() -> (Complements<'static>, oneshot::Receiver<()>) {
        let (sender, dropped) = oneshot::channel();
        let guard = Dropped(Some(sender));
        let complements = Complements::from_futures(async {}, async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        });
        (complements, dropped)
    }

    /// El audio espera a la portada y a la letra: en serie no terminaría.
    #[tokio::test]
    async fn cover_and_lyrics_advance_while_the_audio_arrives() {
        let (cover, cover_done) = oneshot::channel();
        let (lyrics, lyrics_done) = oneshot::channel();
        let mut complements =
            Complements::from_futures(async move { cover.send(()).unwrap() }, async move {
                lyrics.send(()).unwrap()
            });
        let bytes = complements
            .during(async {
                cover_done.await.unwrap();
                lyrics_done.await.unwrap();
                7
            })
            .await;
        assert_eq!(bytes, 7);
        complements.finish(None).await;
    }

    #[tokio::test]
    async fn the_audio_does_not_wait_for_them_and_finish_does() {
        let (release, released) = oneshot::channel::<()>();
        let (lyrics, mut lyrics_done) = oneshot::channel();
        let mut complements = Complements::from_futures(async {}, async move {
            released.await.unwrap();
            lyrics.send(()).unwrap();
        });
        complements.during(async {}).await;
        assert!(lyrics_done.try_recv().is_err());
        release.send(()).unwrap();
        complements.finish(None).await;
        lyrics_done.try_recv().unwrap();
    }

    #[tokio::test]
    async fn a_failed_download_or_a_cancel_drops_what_is_pending() {
        let (mut complements, dropped) = endless_lyrics();
        let failed: Result<(), &str> = complements.during(async { Err("HTTP 403") }).await;
        assert!(failed.is_err());
        drop(complements);
        dropped.await.unwrap();

        let (mut complements, dropped) = endless_lyrics();
        complements.during(async {}).await;
        let token = CancellationToken::new();
        token.cancel();
        complements.finish(Some(&token)).await;
        dropped.await.unwrap();
    }
}
