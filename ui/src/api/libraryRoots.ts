/** Folders of the local library, persisted by the backend (S-33). */
import { invokeCommand } from './tauri';

export interface LibraryRoot {
    path: string;
    /** RFC 3339, or null when the folder was never scanned from the app. */
    last_scan: string | null;
    /** Tracks with a file under this folder. */
    tracks: number;
}

export async function listLibraryRoots(defaultPath: string | null): Promise<LibraryRoot[]> {
    return invokeCommand<LibraryRoot[]>('list_library_roots', { defaultPath });
}

export async function addLibraryRoot(path: string): Promise<void> {
    await invokeCommand<void>('add_library_root', { path });
}

export async function removeLibraryRoot(path: string): Promise<void> {
    await invokeCommand<void>('remove_library_root', { path });
}

export const libraryRootsApi = { listLibraryRoots, addLibraryRoot, removeLibraryRoot };
