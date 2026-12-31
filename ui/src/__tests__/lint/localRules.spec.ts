import { describe, expect, it } from 'vitest'
import { Linter } from 'eslint'
// @ts-expect-error plugin local en JS plano, sin declaraciones de tipos
import syncifyLocal from '../../../eslint-local/index.js'

// Contrato de las dos reglas propias de specs (#259): si dejan de detectar, el
// job de lint se queda verde sin vigilar nada.
function lint(code: string, rule: string): string[] {
  const linter = new Linter({ configType: 'flat' })
  const messages = linter.verify(code, [
    {
      files: ['**/*.js'],
      plugins: { syncify: syncifyLocal },
      rules: { [`syncify/${rule}`]: 'error' },
    },
  ], 'case.js')
  return messages.map((m) => `${m.ruleId}@${m.line}`)
}

describe('syncify/quarantine-only', () => {
  it('rechaza .only y .skip sin marcador', () => {
    expect(lint("it.only('a', () => {})", 'quarantine-only')).toEqual(['syncify/quarantine-only@1'])
    expect(lint("describe.skip('a', () => {})", 'quarantine-only')).toEqual(['syncify/quarantine-only@1'])
  })

  it('acepta el marcador en la misma linea o en la anterior', () => {
    expect(lint("it.skip('a', () => {}) // quarantine: #259", 'quarantine-only')).toEqual([])
    expect(lint("// quarantine: #259\nit.skip('a', () => {})", 'quarantine-only')).toEqual([])
  })

  it('un marcador sin numero de issue no vale', () => {
    expect(lint("// quarantine: pronto\nit.skip('a', () => {})", 'quarantine-only')).toHaveLength(1)
  })

  it('no confunde otros miembros con modificadores', () => {
    expect(lint("it.each([1])('a', () => {}); obj.skip(); it('x', () => {})", 'quarantine-only')).toEqual([])
  })
})

describe('syncify/no-sleep-in-tests', () => {
  it('rechaza esperas de reloj real', () => {
    expect(lint('await new Promise((r) => setTimeout(r, 50))', 'no-sleep-in-tests')).toHaveLength(1)
    expect(lint('await sleep(50)', 'no-sleep-in-tests')).toHaveLength(1)
  })

  it('acepta setTimeout fuera de una promesa y tiempo virtual', () => {
    expect(lint('setTimeout(cb, 10)', 'no-sleep-in-tests')).toEqual([])
    expect(lint('await vi.advanceTimersByTimeAsync(50)', 'no-sleep-in-tests')).toEqual([])
  })
})

describe('syncify/no-inline-error-extraction', () => {
  it('rechaza extracciones inline de error.message en ternarios', () => {
    expect(
      lint('const msg = e instanceof Error ? e.message : String(e)', 'no-inline-error-extraction'),
    ).toEqual(['syncify/no-inline-error-extraction@1'])
    expect(
      lint("const msg = err instanceof Error ? err.message : 'Fallback'", 'no-inline-error-extraction'),
    ).toEqual(['syncify/no-inline-error-extraction@1'])
    expect(
      lint(
        "const msg = err instanceof Error && err.message.trim() !== '' ? err.message : 'Fallback'",
        'no-inline-error-extraction',
      ),
    ).toEqual(['syncify/no-inline-error-extraction@1'])
    expect(
      lint(
        'const msg = result.reason instanceof Error ? result.reason.message : String(result.reason)',
        'no-inline-error-extraction',
      ),
    ).toEqual(['syncify/no-inline-error-extraction@1'])
    expect(
      lint(
        "const msg = typeof err === 'string' ? err : err instanceof Error ? err.message : String(err)",
        'no-inline-error-extraction',
      ),
    ).toEqual(['syncify/no-inline-error-extraction@1'])
  })

  it('rechaza extracciones inline de error.message en sentencias if', () => {
    expect(
      lint('function f(e) { if (e instanceof Error) return e.message; return String(e) }', 'no-inline-error-extraction'),
    ).toEqual(['syncify/no-inline-error-extraction@1'])
    expect(
      lint('function f(e) { if (e instanceof Error && e.message) return e.message; return "fallback" }', 'no-inline-error-extraction'),
    ).toEqual(['syncify/no-inline-error-extraction@1'])
    expect(
      lint("function f(e) { if (e instanceof Error && e.message.trim() !== '') return e.message; return 'fallback' }", 'no-inline-error-extraction'),
    ).toEqual(['syncify/no-inline-error-extraction@1'])
    expect(
      lint('function f(e) { if (e instanceof Error) { return e.message } }', 'no-inline-error-extraction'),
    ).toEqual(['syncify/no-inline-error-extraction@1'])
    expect(
      lint('let msg = ""; if (e instanceof Error) msg = e.message', 'no-inline-error-extraction'),
    ).toEqual(['syncify/no-inline-error-extraction@1'])
    expect(
      lint('if (e instanceof Error) { error.value = e.message || "Fallback" }', 'no-inline-error-extraction'),
    ).toEqual(['syncify/no-inline-error-extraction@1'])
  })

  it('acepta formatActionError y comprobaciones instanceof Error que no extraen .message', () => {
    expect(lint('const msg = formatActionError(e)', 'no-inline-error-extraction')).toEqual([])
    expect(
      lint('const err = e instanceof Error ? e : new Error(String(e))', 'no-inline-error-extraction'),
    ).toEqual([])
    expect(lint('if (e instanceof Error) { throw e }', 'no-inline-error-extraction')).toEqual([])
    expect(
      lint('function f(error) { if (error instanceof Error) return `err:${error.name}:${error.message}` }', 'no-inline-error-extraction'),
    ).toEqual([])
    expect(
      lint(
        'function f(data) { if (data instanceof Error) { return { name: data.name, message: sanitize(data.message), stack: data.stack } } }',
        'no-inline-error-extraction',
      ),
    ).toEqual([])
    expect(
      lint(
        'function f(error) { if (error instanceof Error) { const p = parse(error.message); if (p) throw new Error(p); throw error } }',
        'no-inline-error-extraction',
      ),
    ).toEqual([])
  })
})
