/**
 * Parser TTML (Apple Music y compatibles) del lado UI: produce las mismas
 * líneas que `parseLrc`, con el fin de cada línea y de cada sílaba/palabra
 * cuando el documento lo trae. Un TTML sin tiempos devuelve `[]`: el llamador
 * lo trata como texto plano.
 */
import type { BackingLine, LyricVoice, LyricWord, ParsedLyricLine } from './lrcParser';
import { formatClock } from './lrcParser';

const TTM_NS = 'http://www.w3.org/ns/ttml#metadata';
/** Espacio del crédito que el motor añade al TTML canónico (ADR-0030). */
const CREDIT_NS = 'urn:syncify:lyrics';
/** XML de terceros: el mismo tope que el motor. */
const MAX_TTML_LENGTH = 2 * 1024 * 1024;

/** Atribución que una Fuente exige mostrar junto a su letra. */
export interface LyricsCredit {
    source: string;
    url: string;
    by?: string;
    byUrl?: string;
}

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

function ttmAttribute(el: Element, name: string): string {
    return el.getAttribute(`ttm:${name}`) ?? el.getAttributeNS(TTM_NS, name) ?? '';
}

/** Traducciones y transliteraciones viven en spans propios; no son la letra cantada. */
function isAuxiliarySpan(el: Element): boolean {
    return ttmAttribute(el, 'role').startsWith('x-');
}

function isBackingSpan(el: Element): boolean {
    return ttmAttribute(el, 'role') === 'x-bg';
}

function localName(node: Node): string {
    return ((node as Element).localName ?? node.nodeName).toLowerCase();
}

interface Collected {
    words: LyricWord[];
    text: string;
    firstStart: number | null;
    lastEnd: number | null;
    /** Spans `x-bg`: los coros, que tienen su propio texto y su propio tiempo. */
    backing: Element[];
}

/** Recorre un `<p>` en orden de documento: spans temporizados → palabras; el texto suelto entre ellos pega al anterior. */
function collectParagraph(p: Element): Collected {
    const words: LyricWord[] = [];
    let text = '';
    let looseText = '';
    let firstStart: number | null = null;
    let lastEnd: number | null = null;
    const backing: Element[] = [];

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
        if (isBackingSpan(el)) { backing.push(el); return; }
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
    return { words, text: text.replace(/\s+/g, ' ').trim(), firstStart, lastEnd, backing };
}

const inOrder = (words: LyricWord[]) => words.every((word, i) => i === 0 || word.startSec >= words[i - 1].startSec);

/** Coros de una línea, sin los paréntesis con que algunas Fuentes los marcan. */
function collectBacking(spans: Element[], lineStart: number | null): BackingLine | null {
    const words: LyricWord[] = [];
    const texts: string[] = [];
    let start: number | null = null;
    let end: number | null = null;
    for (const span of spans) {
        const part = collectParagraph(span);
        if (part.text === '') continue;
        texts.push(part.text);
        start = start ?? parseTtmlTime(span.getAttribute('begin')) ?? part.firstStart;
        end = parseTtmlTime(span.getAttribute('end')) ?? part.lastEnd ?? end;
        if (words.length > 0 && part.words.length > 0) words[words.length - 1].text += ' ';
        words.push(...part.words);
    }
    const startSec = start ?? lineStart;
    const bare = (text: string) => text.replace(/[()]/g, '');
    const text = bare(texts.join(' ')).trim();
    if (text === '' || startSec === null) return null;
    const line: BackingLine = {
        startSec,
        text,
        words: inOrder(words) ? words.map(word => ({ ...word, text: bare(word.text) })) : [],
    };
    if (end !== null && end > startSec) line.endSec = end;
    return line;
}

/** `ttm:agent` de la línea o de su bloque. */
function agentOf(p: Element): string {
    for (let el: Element | null = p; el; el = el.parentElement) {
        const agent = ttmAttribute(el, 'agent');
        if (agent) return agent;
    }
    return '';
}

/**
 * Voz de cada cantante. El primero de la cabecera que canta es el principal y
 * no se marca; con una sola voz no se marca ninguna.
 */
function assignVoices(xml: Document, sungBy: string[]): Map<string, LyricVoice> {
    const used = new Set(sungBy.filter(Boolean));
    const voices = new Map<string, LyricVoice>();
    if (used.size < 2) return voices;
    const declared = Array.from(xml.getElementsByTagNameNS('*', 'agent'));
    const idOf = (el: Element) => el.getAttribute('xml:id') ?? '';
    const groups = new Set(declared.filter(el => el.getAttribute('type') === 'group').map(idOf));
    const singers = [...new Set([...declared.map(idOf), ...used])].filter(id => used.has(id) && !groups.has(id));
    for (const id of singers.slice(1)) voices.set(id, 'other');
    for (const id of used) if (groups.has(id)) voices.set(id, 'group');
    return voices;
}

export function isTtmlDocument(content: string): boolean {
    return /^\s*(?:<\?xml[^>]*\?>\s*)?(?:<!--[\s\S]*?-->\s*)*<(?:\w+:)?tt[\s>]/i.test(content);
}

function parseXml(content: string): Document | null {
    if (typeof DOMParser === 'undefined' || content.length > MAX_TTML_LENGTH) return null;
    // Sin DTD no hay entidades que expandir.
    if (/<!DOCTYPE/i.test(content)) return null;
    const doc = new DOMParser().parseFromString(content, 'application/xml');
    return doc.getElementsByTagName('parsererror').length > 0 ? null : doc;
}

/** Líneas temporizadas del TTML, ordenadas por inicio. `[]` si no hay `<p>` con tiempo. */
export function parseTtml(content: string): ParsedLyricLine[] {
    const xml = content ? parseXml(content) : null;
    if (!xml) return [];
    const lines: ParsedLyricLine[] = [];
    const agents = new Map<ParsedLyricLine, string>();
    for (const p of Array.from(xml.getElementsByTagNameNS('*', 'p'))) {
        const { words, text, firstStart, lastEnd, backing: backingSpans } = collectParagraph(p);
        const declared = parseTtmlTime(p.getAttribute('begin')) ?? firstStart;
        const backing = collectBacking(backingSpans, declared);
        const begin = declared ?? backing?.startSec ?? null;
        if (begin === null) continue;
        const end = parseTtmlTime(p.getAttribute('end')) ?? lastEnd;
        const line: ParsedLyricLine = {
            timeSec: begin,
            label: formatClock(begin),
            text,
            words: inOrder(words) ? words : [],
        };
        if (end !== null && end > begin) line.endSec = end;
        if (backing) line.backing = backing;
        if (text !== '') agents.set(line, agentOf(p));
        lines.push(line);
    }
    const voices = assignVoices(xml, [...agents.values()]);
    for (const [line, agent] of agents) {
        const voice = voices.get(agent);
        if (voice) line.voice = voice;
    }
    return lines.sort((a, b) => a.timeSec - b.timeSec);
}

/** Crédito del TTML canónico; solo enlaces `https`. */
export function ttmlCredit(content: string): LyricsCredit | null {
    const el = parseXml(content)?.getElementsByTagNameNS(CREDIT_NS, 'credit')[0];
    const attribute = (name: string) => el?.getAttribute(name)?.trim() ?? '';
    const source = attribute('source');
    const url = attribute('url');
    if (!source || !url.startsWith('https://')) return null;
    const credit: LyricsCredit = { source, url };
    if (attribute('by')) credit.by = attribute('by');
    if (attribute('byUrl').startsWith('https://')) credit.byUrl = attribute('byUrl');
    return credit;
}

/** Texto de una línea con sus coros entre paréntesis, para las vistas de texto. */
export function lineWithBacking(line: Pick<ParsedLyricLine, 'text' | 'backing'>): string {
    return [line.text, line.backing ? `(${line.backing.text})` : ''].filter(Boolean).join(' ');
}

/** Texto de un TTML sin tiempos, una línea por `<p>`; los separadores de `<div>` quedan como línea en blanco. */
export function ttmlPlainText(content: string): string {
    const xml = content ? parseXml(content) : null;
    if (!xml) return content;
    const textOf = (p: Element) => {
        const { text, backing } = collectParagraph(p);
        return lineWithBacking({ text, backing: collectBacking(backing, 0) ?? undefined });
    };
    const blocks: string[] = [];
    for (const div of Array.from(xml.getElementsByTagNameNS('*', 'div'))) {
        const lines = Array.from(div.getElementsByTagNameNS('*', 'p'))
            .map(textOf)
            .filter(Boolean);
        if (lines.length > 0) blocks.push(lines.join('\n'));
    }
    if (blocks.length > 0) return blocks.join('\n\n');
    return Array.from(xml.getElementsByTagNameNS('*', 'p')).map(textOf).filter(Boolean).join('\n');
}
