import { describe, it, expect, vi, afterEach } from 'vitest'
import { copyText } from '@/utils/clipboard'

const originalClipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard')

function setClipboard(value: unknown) {
  Object.defineProperty(navigator, 'clipboard', { value, configurable: true })
}

/** jsdom has no execCommand: define one and record what was selected. */
function stubExecCommand(result: boolean) {
  const copied: string[] = []
  const execCommand = vi.fn(() => {
    copied.push((document.activeElement as HTMLTextAreaElement).value)
    return result
  })
  Object.defineProperty(document, 'execCommand', { value: execCommand, configurable: true })
  return { execCommand, copied }
}

afterEach(() => {
  if (originalClipboard) Object.defineProperty(navigator, 'clipboard', originalClipboard)
  else delete (navigator as unknown as Record<string, unknown>).clipboard
  delete (document as unknown as Record<string, unknown>).execCommand
  document.body.innerHTML = ''
})

describe('copyText', () => {
  it('uses the async clipboard when it works', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined)
    setClipboard({ writeText })
    const { execCommand } = stubExecCommand(true)

    await copyText('hello')

    expect(writeText).toHaveBeenCalledWith('hello')
    expect(execCommand).not.toHaveBeenCalled()
  })

  it('falls back to execCommand on NotAllowedError, restoring focus', async () => {
    setClipboard({ writeText: vi.fn().mockRejectedValue(new DOMException('nope', 'NotAllowedError')) })
    const { execCommand, copied } = stubExecCommand(true)
    const button = document.body.appendChild(document.createElement('button'))
    button.focus()

    await copyText('report')

    expect(execCommand).toHaveBeenCalledWith('copy')
    expect(copied).toEqual(['report'])
    expect(document.querySelector('textarea')).toBeNull()
    expect(document.activeElement).toBe(button)
  })

  it('falls back to execCommand when there is no clipboard API', async () => {
    setClipboard(undefined)
    const { copied } = stubExecCommand(true)

    await copyText('path')

    expect(copied).toEqual(['path'])
  })

  it('throws a readable error when both ways fail', async () => {
    setClipboard({ writeText: vi.fn().mockRejectedValue(new DOMException('nope', 'NotAllowedError')) })
    stubExecCommand(false)

    await expect(copyText('x')).rejects.toThrow('Clipboard is not available')
    expect(document.querySelector('textarea')).toBeNull()
  })
})
