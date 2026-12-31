/**
 * Cambio Cozy/Compact (reporte #1 de la beta): se anima con un fundido de #app
 * y NUNCA con document.startViewTransition, que en WebKitGTK 2.52 cierra la app
 * con SIGSEGV (lo reprodujo el e2e page_skeleton).
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, resolve } from 'node:path'

const motion = vi.hoisted(() => ({ ms: 200 }))
vi.mock('@/design/motion', async (importOriginal) => ({
    ...(await importOriginal<object>()),
    motionMs: () => motion.ms,
}))
vi.mock('@/api/tauri', () => ({ invokeCommand: vi.fn().mockResolvedValue(null) }))

import { invokeCommand } from '@/api/tauri'
import { useDensity, resetDensityForTests, DENSITY_STORAGE_KEY } from '@/composables/useDensity'

describe('cambio de densidad', () => {
    let app: HTMLElement
    let animate: ReturnType<typeof vi.fn>
    let viewTransition: ReturnType<typeof vi.fn>

    beforeEach(() => {
        vi.useFakeTimers()
        app = document.createElement('div')
        app.id = 'app'
        document.body.appendChild(app)
        animate = vi.fn(() => ({ cancel: vi.fn(), finished: Promise.resolve() }))
        ;(app as unknown as { animate: unknown }).animate = animate
        viewTransition = vi.fn()
        ;(document as unknown as { startViewTransition: unknown }).startViewTransition = viewTransition
        motion.ms = 200
        resetDensityForTests()
    })

    afterEach(() => {
        app.remove()
        delete (document as unknown as { startViewTransition?: unknown }).startViewTransition
        vi.useRealTimers()
    })

    it('funde la ventana y no llama a startViewTransition aunque exista', async () => {
        const { setDensity, density } = useDensity()
        setDensity('compact')
        expect(viewTransition).not.toHaveBeenCalled()
        expect(animate).toHaveBeenCalledTimes(1)
        await vi.advanceTimersByTimeAsync(200)
        expect(density.value).toBe('compact')
        expect(viewTransition).not.toHaveBeenCalled()
    })

    it('con movimiento reducido el cambio es inmediato y sin animación', () => {
        motion.ms = 0
        const { setDensity, density } = useDensity()
        setDensity('compact')
        expect(density.value).toBe('compact')
        expect(animate).not.toHaveBeenCalled()
        expect(viewTransition).not.toHaveBeenCalled()
    })

    it('syncFromBackend restores cozy default when backend key is missing or invalid', async () => {
        motion.ms = 0
        const { setDensity, syncFromBackend, density } = useDensity()
        setDensity('compact')
        expect(density.value).toBe('compact')
        expect(localStorage.getItem(DENSITY_STORAGE_KEY)).toBe('compact')
        expect(document.documentElement.dataset.density).toBe('compact')
        expect(document.documentElement.classList.contains('density-compact')).toBe(true)

        vi.mocked(invokeCommand).mockResolvedValueOnce({})
        expect(await syncFromBackend()).toBe(true)

        expect(density.value).toBe('cozy')
        expect(document.documentElement.dataset.density).toBe('cozy')
        expect(document.documentElement.classList.contains('density-compact')).toBe(false)
        expect(localStorage.getItem(DENSITY_STORAGE_KEY)).toBe('cozy')

        setDensity('compact')
        vi.mocked(invokeCommand).mockResolvedValueOnce({ [DENSITY_STORAGE_KEY]: 'invalid-mode' })
        expect(await syncFromBackend()).toBe(true)

        expect(density.value).toBe('cozy')
        expect(document.documentElement.dataset.density).toBe('cozy')
        expect(document.documentElement.classList.contains('density-compact')).toBe(false)
        expect(localStorage.getItem(DENSITY_STORAGE_KEY)).toBe('cozy')
    })
})

describe('View Transitions fuera de la app', () => {
    it('ningún archivo de ui/src llama a startViewTransition', () => {
        const root = resolve(__dirname, '../..')
        const offenders: string[] = []
        const walk = (dir: string) => {
            for (const name of readdirSync(dir)) {
                const path = join(dir, name)
                if (statSync(path).isDirectory()) {
                    if (name !== '__tests__') walk(path)
                } else if (/\.(ts|vue|js)$/.test(name)) {
                    const code = readFileSync(path, 'utf-8')
                        .replace(/\/\*[\s\S]*?\*\//g, '')
                        .replace(/\/\/.*$/gm, '')
                    if (/startViewTransition\s*\(|\bstartViewTransition\b\s*\?\.\s*\(/.test(code)) offenders.push(path)
                }
            }
        }
        walk(root)
        expect(offenders).toEqual([])
    })
})
