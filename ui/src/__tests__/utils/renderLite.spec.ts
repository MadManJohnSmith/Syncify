import { describe, it, expect } from 'vitest'
import fs from 'node:fs'
import path from 'node:path'
import { applyRenderLite, RENDER_LITE_CLASS, shouldUseRenderLite } from '@/utils/renderLite'

describe('renderLite (#489)', () => {
    it('activa el pintado ligero en Linux, donde WebKitGTK corre sin composición', () => {
        expect(shouldUseRenderLite('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15')).toBe(true)
        expect(shouldUseRenderLite('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/120')).toBe(false)
        expect(shouldUseRenderLite('Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0) AppleWebKit/605.1.15')).toBe(false)
        expect(shouldUseRenderLite('Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36')).toBe(false)
    })

    it('pone y quita la clase en la raíz', () => {
        const root = document.createElement('html')
        expect(applyRenderLite(root, 'X11; Linux x86_64')).toBe(true)
        expect(root.classList.contains(RENDER_LITE_CLASS)).toBe(true)
        expect(applyRenderLite(root, 'Windows NT 10.0')).toBe(false)
        expect(root.classList.contains(RENDER_LITE_CLASS)).toBe(false)
    })

    it('con la ruta acelerada (#54) Linux conserva los efectos', () => {
        const linux = 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15'
        expect(shouldUseRenderLite(linux, 'accelerated')).toBe(false)
        expect(shouldUseRenderLite(linux, 'compatible')).toBe(true)
        // Sin ruta publicada (backend antiguo o test) se asume CPU, como antes.
        expect(shouldUseRenderLite(linux, undefined)).toBe(true)
        expect(shouldUseRenderLite(linux, 'bogus')).toBe(true)
    })

    it('lee la ruta que publica el backend en window', () => {
        const root = document.createElement('html')
        const w = window as unknown as { __SYNCIFY_RENDER_ROUTE__?: string }
        w.__SYNCIFY_RENDER_ROUTE__ = 'accelerated'
        try {
            expect(applyRenderLite(root, 'X11; Linux x86_64')).toBe(false)
            expect(root.classList.contains(RENDER_LITE_CLASS)).toBe(false)
        } finally {
            delete w.__SYNCIFY_RENDER_ROUTE__
        }
    })
})

describe('CSS de render-lite (#489)', () => {
    const css = fs.readFileSync(path.resolve(__dirname, '../../styles/main.css'), 'utf-8')

    it('quita backdrop-filter y blur de toda la raíz', () => {
        const start = css.indexOf('html.render-lite *,')
        expect(start).toBeGreaterThan(-1)
        const rule = css.slice(start, css.indexOf('}', start))
        expect(rule).toContain('backdrop-filter: none !important')
        expect(rule).toContain('-webkit-backdrop-filter: none !important')
        for (const clamp of ['blur-sm', 'blur-md', 'blur-lg', 'blur-xl', 'blur-2xl', 'blur-3xl']) {
            expect(css).toContain(`[class*='${clamp}']`)
        }
    })

    it('neutraliza las animaciones infinitas, incluidos los spinners', () => {
        const start = css.indexOf('html.render-lite .animate-pulse,')
        expect(start).toBeGreaterThan(-1)
        const rule = css.slice(start, css.indexOf('}', start))
        for (const selector of [
            '.animate-pulse',
            '.animate-spin',
            '.animate-bounce',
            '.animate-ping',
            '.animate-spin-slow',
            '.animate-shine',
            '.animate-shimmer',
            '.animate-loading-bar',
            '.progress-shine',
            '.logo-container',
        ]) {
            expect(rule).toContain(selector)
        }
        expect(rule).toContain('animation: none !important')
    })
})
