import { describe, it, expect, vi } from 'vitest'
import { createQueryFeeder } from '../../composables/libraryPlayFromHere'

interface Row { id: number }

function pageOf(ids: number[], hasMore: boolean) {
    return Promise.resolve({ tracks: ids.map(id => ({ id })), has_more: hasMore });
}

const toPlayerTrack = (row: Row) => ({ id: row.id, title: `T${row.id}`, artist: 'X' });

describe('createQueryFeeder (#798)', () => {
    it('pide páginas consecutivas de la consulta desde el offset inicial', async () => {
        const fetchPage = vi.fn()
            .mockReturnValueOnce(pageOf([11, 12], true))
            .mockReturnValueOnce(pageOf([13], false));
        const feed = createQueryFeeder({ fetchPage, startOffset: 10, pageSize: 2, toPlayerTrack });

        const first = await feed();
        const second = await feed();
        const third = await feed();

        expect(first.map(t => t.id)).toEqual([11, 12]);
        expect(second.map(t => t.id)).toEqual([13]);
        expect(third).toEqual([]);
        expect(fetchPage.mock.calls).toEqual([[10, 2], [12, 2]]);
    });

    it('una página vacía cierra la consulta aunque diga has_more', async () => {
        const fetchPage = vi.fn().mockReturnValue(pageOf([], true));
        const feed = createQueryFeeder({ fetchPage, startOffset: 0, toPlayerTrack });

        expect(await feed()).toEqual([]);
        expect(await feed()).toEqual([]);
        expect(fetchPage).toHaveBeenCalledTimes(1);
    });
});
