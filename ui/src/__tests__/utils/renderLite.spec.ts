import { describe, it, expect } from 'vitest'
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
})
