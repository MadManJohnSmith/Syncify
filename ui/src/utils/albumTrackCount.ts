/**
 * C-16 (decisión 3 del usuario, 22 dic: «Ambas»): cuando las pistas que hay en
 * la biblioteca no coinciden con las que declara el servicio se muestran los
 * dos números, «8 of 12 tracks». C-18: un álbum sin lista de pistas expandida
 * no dice «0 tracks» sino «Tracklist not expanded».
 */
export function formatAlbumTrackCount(
    live: number | null | undefined,
    declared?: number | null,
    isStub?: boolean | null,
): string {
    const have = Math.max(0, live ?? 0)
    const total = declared && declared > 0 ? declared : null
    if (have === 0 && isStub) return total ? `Tracklist not expanded · ${total} tracks` : 'Tracklist not expanded'
    if (total !== null && total !== have) return `${have} of ${total} tracks`
    return `${have} ${have === 1 ? 'track' : 'tracks'}`
}
