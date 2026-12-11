/**
 * Puerta de #741: encolar una descarga tiene UN solo camino.
 *
 * - La UI solo llama al comando `enqueue_downloads`, y solo desde
 *   `ui/src/api/downloadEnqueue.ts`.
 * - Los comandos que antes encolaban por su cuenta no existen ya: ni en
 *   `generate_handler!` ni en ninguna fuente de la UI.
 * - `run_library_action` no encola descargas (`queue_download`).
 *
 * Si esta puerta falla, no se añade una excepción: la vista o el comando
 * nuevo pasan por `enqueueDownloads`.
 */
import { describe, it, expect } from 'vitest'
import fs from 'node:fs'
import path from 'node:path'

const uiSrc = path.resolve(__dirname, '../..')
const mainRs = path.resolve(__dirname, '../../../../src-tauri/src/main.rs')
const WRAPPER = path.join('api', 'downloadEnqueue.ts')

const REMOVED_COMMANDS = [
    'add_to_queue',
    'add_batch_to_queue',
    'enqueue_download',
    'enqueue_tracks',
    'enqueue_eligible_batch',
    'queue_downloads',
    'create_download_job',
    'create_catalog_download_job',
    'import_from_url',
    'download_tidal_single_track',
    'force_redownload_tracks',
]

function productionSources(dir = uiSrc, out: string[] = []): string[] {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name)
        if (entry.isDirectory()) {
            if (entry.name === '__tests__' || entry.name === 'node_modules') continue
            productionSources(full, out)
        } else if (/\.(ts|vue)$/.test(entry.name) && !/\.(spec|test)\./.test(entry.name)) {
            out.push(full)
        }
    }
    return out
}

function quoted(name: string): RegExp {
    return new RegExp(`['"\`]${name}['"\`]`)
}

describe('#741: un solo camino para encolar descargas', () => {
    const sources = productionSources().map((file) => ({
        rel: path.relative(uiSrc, file),
        text: fs.readFileSync(file, 'utf8'),
    }))

    it('solo api/downloadEnqueue.ts invoca enqueue_downloads', () => {
        const callers = sources.filter((s) => quoted('enqueue_downloads').test(s.text)).map((s) => s.rel)
        expect(callers).toEqual([WRAPPER])
    })

    it('ninguna fuente de la UI invoca un comando de encolado retirado', () => {
        const offenders: string[] = []
        for (const { rel, text } of sources) {
            for (const name of REMOVED_COMMANDS) {
                if (quoted(name).test(text)) offenders.push(`${rel}: ${name}`)
            }
        }
        expect(offenders).toEqual([])
    })

    it('ninguna vista llama a un wrapper retirado', () => {
        const wrappers = [
            'addToQueue',
            'addBatchToQueue',
            'enqueueDownload',
            'enqueueTracks',
            'enqueueEligibleBatch',
            'queueDownloads',
            'createDownloadJob',
            'createCatalogDownloadJob',
            'importFromUrl',
            'downloadTidalSingleTrack',
            'forceRedownloadTracks',
        ]
        const offenders: string[] = []
        for (const { rel, text } of sources) {
            for (const name of wrappers) {
                if (new RegExp(`\\b${name}\\b`).test(text)) offenders.push(`${rel}: ${name}`)
            }
        }
        expect(offenders).toEqual([])
    })

    it('la acción por lotes queue_download no sale por run_library_action', () => {
        // `runLibraryAction` es el único sitio que conoce ambos nombres: reenvía
        // la acción de descarga al wrapper único y no la manda al comando.
        const library = sources.find((s) => s.rel === path.join('api', 'library.ts'))!
        const body = library.text.slice(library.text.indexOf('export async function runLibraryAction'))
        const fnEnd = body.indexOf('\n}\n')
        const fn = body.slice(0, fnEnd)
        const downloadBranch = fn.indexOf("'queue_download'")
        const invokeRunAction = fn.indexOf("'run_library_action'")
        expect(downloadBranch).toBeGreaterThanOrEqual(0)
        expect(fn).toContain("target: 'selection'")
        expect(invokeRunAction).toBeGreaterThan(downloadBranch)
    })

    it('el backend registra enqueue_downloads y ningún comando de encolado retirado', () => {
        if (!fs.existsSync(mainRs)) return
        const main = fs.readFileSync(mainRs, 'utf8')
        // Ignora líneas comentadas: un comando «registrado» en un comentario no cuenta.
        const code = main
            .split('\n')
            .filter((line) => !line.trim().startsWith('//'))
            .join('\n')
        expect(code).toMatch(/commands::enqueue_downloads\b/)
        const registered = REMOVED_COMMANDS.filter((name) =>
            new RegExp(`commands::(?:[a-z_]+::)?${name}\\s*,`).test(code),
        )
        expect(registered).toEqual([])
    })
})
