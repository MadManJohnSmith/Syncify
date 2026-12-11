/**
 * Parser TTML (Apple Music y compatibles) del lado UI: produce las mismas
 * líneas que `parseLrc`, con el fin de cada línea y de cada sílaba/palabra
 * cuando el documento lo trae. Un TTML sin tiempos devuelve `[]`: el llamador
 * lo trata como texto plano.
 */
import type { LyricWord, ParsedLyricLine } from './lrcParser';
import { formatClock } from './lrcParser';

/** `1:02.5`, `01:02:03.25`, `12.5s`, `250ms`, `12.5` → segundos; `null` si no es un tiempo. */
export function parseTtmlTime(raw: string | null | undefined): number | null {
    const value = (raw ?? '').trim();
    if (!value) return null;
    let m = /^(\d+):(\d{1,2}):(\d{1,2}(?:\.\d+)?)$/.exec(value);
    if (m) return Number(m[1]) * 3600 + Number(m[2]) * 60 + Number(m[3]);
    m = /^(\d+):(\d{1,2}(?:\.\d+)?)$/.exec(value);
    if (m) return Number(m[1]) * 60 + Number(m[2]);
    m = /^(\d+(?:\.\d+)?)(ms|s|m|h)?$/.exec(value);
    if (!m) return null;
    const n = Number(m[1]);
    switch (m[2]) {
        case 'ms': return n / 1000;
        case 'm': return n * 60;
        case 'h': return n * 3600;
        default: return n;
    }
}

/** Traducciones y transliteraciones viven en spans propios; no son la letra cantada. */
function isAuxiliarySpan(el: Element): boolean {
    const role = el.getAttribute('ttm:role') ?? el.getAttributeNS('http://www.w3.org/ns/ttml#metadata', 'role') ?? '';
    return role.startsWith('x-');
}

function localName(node: Node): string {
    return ((node as Element).localName ?? node.nodeName).toLowerCase();
}

interface Collected {
    words: LyricWord[];
    text: string;
    firstStart: number | null;
    lastEnd: number | null;
}

/** Recorre un `<p>` en orden de documento: spans temporizados → palabras; el texto suelto entre ellos pega al anterior. */
function collectParagraph(p: Element): Collected {
    const words: LyricWord[] = [];
    let text = '';
    let looseText = '';
    let firstStart: number | null = null;
    let lastEnd: number | null = null;

    const appendLoose = (value: string) => {
        text += value;
        if (words.length > 0) words[words.length - 1].text += value;
        else looseText += value;
    };

    const visit = (node: Node) => {
        if (node.nodeType === 3) {
            appendLoose((node.textContent ?? '').replace(/\s+/g, ' '));
            return;
        }
        if (node.nodeType !== 1) return;
        const el = node as Element;
        const name = localName(el);
        if (name === 'br') { appendLoose(' '); return; }
        if (name !== 'span') { el.childNodes.forEach(visit); return; }
        if (isAuxiliarySpan(el)) return;

        const begin = parseTtmlTime(el.getAttribute('begin'));
        const nested = Array.from(el.childNodes).some(child => child.nodeType === 1 && localName(child) === 'span');
        if (begin === null || nested) { el.childNodes.forEach(visit); return; }

        const end = parseTtmlTime(el.getAttribute('end'));
        const spanText = (el.textContent ?? '').replace(/\s+/g, ' ');
        if (spanText === '') return;
        text += spanText;
        const word: LyricWord = { startSec: begin, text: spanText };
        if (end !== null && end >= begin) word.endSec = end;
        words.push(word);
        firstStart = firstStart ?? begin;
        lastEnd = end ?? lastEnd;
    };
    p.childNodes.forEach(visit);

    if (looseText.trim() !== '' && words.length > 0) {
        // Texto antes del primer span temporizado: se une a la primera palabra.
        words[0].text = looseText.replace(/^\s+/, '') + words[0].text;
    }
    if (words.length > 0) {
        words[0].text = words[0].text.replace(/^\s+/, '');
        words[words.length - 1].text = words[words.length - 1].text.replace(/\s+$/, '');
    }
    return { words, text: text.replace(/\s+/g, ' ').trim(), firstStart, lastEnd };
}

export function isTtmlDocument(content: string): boolean {
    return /^\s*(?:<\?xml[^>]*\?>\s*)?(?:<!--[\s\S]*?-->\s*)*<(?:\w+:)?tt[\s>]/i.test(content);
}

function parseXml(content: string): Document | null {
    if (typeof DOMParser === 'undefined') return null;
    const doc = new DOMParser().parseFromString(content, 'application/xml');
    return doc.getElementsByTagName('parsererror').length > 0 ? null : doc;
}

/** Líneas temporizadas del TTML, ordenadas por inicio. `[]` si no hay `<p>` con tiempo. */
export function parseTtml(content: string): ParsedLyricLine[] {
    const xml = content ? parseXml(content) : null;
    if (!xml) return [];
    const lines: ParsedLyricLine[] = [];
    for (const p of Array.from(xml.getElementsByTagNameNS('*', 'p'))) {
        const { words, text, firstStart, lastEnd } = collectParagraph(p);
        const begin = parseTtmlTime(p.getAttribute('begin')) ?? firstStart;
        if (begin === null) continue;
        const end = parseTtmlTime(p.getAttribute('end')) ?? lastEnd;
        const ordered = words.every((word, i) => i === 0 || word.startSec >= words[i - 1].startSec);
        const line: ParsedLyricLine = {
            timeSec: begin,
            label: formatClock(begin),
            text,
            words: ordered ? words : [],
        };
        if (end !== null && end > begin) line.endSec = end;
        lines.push(line);
    }
    return lines.sort((a, b) => a.timeSec - b.timeSec);
}

/** Texto de un TTML sin tiempos, una línea por `<p>`; los separadores de `<div>` quedan como línea en blanco. */
export function ttmlPlainText(content: string): string {
    const xml = content ? parseXml(content) : null;
    if (!xml) return content;
    const blocks: string[] = [];
    for (const div of Array.from(xml.getElementsByTagNameNS('*', 'div'))) {
        const lines = Array.from(div.getElementsByTagNameNS('*', 'p'))
            .map(p => collectParagraph(p).text)
            .filter(Boolean);
        if (lines.length > 0) blocks.push(lines.join('\n'));
    }
    if (blocks.length > 0) return blocks.join('\n\n');
    return Array.from(xml.getElementsByTagNameNS('*', 'p')).map(p => collectParagraph(p).text).filter(Boolean).join('\n');
}
