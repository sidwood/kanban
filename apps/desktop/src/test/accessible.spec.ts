// cspell:words spinbutton
import { afterEach, describe, expect, it } from 'vitest'
import { accessibleName, namesOf, roleOf } from './accessible'

function mountHtml(html: string): HTMLElement {
  document.body.innerHTML = html
  return document.body
}

afterEach(() => {
  document.body.innerHTML = ''
})

describe('roleOf', () => {
  it('reads an explicit role over the one the tag implies', () => {
    const root = mountHtml('<div role="dialog" id="d"></div><button role="tab" id="b">One</button>')
    expect(roleOf(root.querySelector('#d')!)).toBe('dialog')
    expect(roleOf(root.querySelector('#b')!)).toBe('tab')
  })

  it('names the role a tag implies', () => {
    const root = mountHtml(
      '<button id="b">Go</button><a id="l" href="/x">Go</a><a id="n">Go</a><h2 id="h">Go</h2>' +
        '<ul id="u"><li id="i">Go</li></ul><select id="s"></select><textarea id="t"></textarea>' +
        '<input id="c" type="checkbox"><input id="r" type="radio"><input id="x" type="text">' +
        '<input id="m" type="submit"><table id="tb"></table><article id="a"></article>' +
        '<input id="q" type="number"><input id="g" type="range">',
    )
    const role = (id: string): string | null => roleOf(root.querySelector(`#${id}`)!)
    expect(role('b')).toBe('button')
    expect(role('l')).toBe('link')
    expect(role('n')).toBeNull()
    expect(role('h')).toBe('heading')
    expect(role('u')).toBe('list')
    expect(role('i')).toBe('listitem')
    expect(role('s')).toBe('combobox')
    expect(role('t')).toBe('textbox')
    expect(role('c')).toBe('checkbox')
    expect(role('r')).toBe('radio')
    expect(role('x')).toBe('textbox')
    expect(role('m')).toBe('button')
    expect(role('tb')).toBe('table')
    expect(role('a')).toBe('article')
    expect(role('q')).toBe('spinbutton')
    expect(role('g')).toBe('slider')
  })

  it('gives a hidden input no role at all', () => {
    const root = mountHtml('<input id="hid" type="hidden" value="record-7">')
    expect(roleOf(root.querySelector('#hid')!)).toBeNull()
  })
})

describe('accessibleName', () => {
  it('prefers the element a label points at over its own aria-label', () => {
    const root = mountHtml(
      '<h2 id="heading">Backlog</h2><section id="s" aria-labelledby="heading" aria-label="ignored"></section>',
    )
    expect(accessibleName(root.querySelector('#s')!)).toBe('Backlog')
  })

  it('reads aria-label before the text', () => {
    const root = mountHtml('<button id="b" aria-label="Close panel">x</button>')
    expect(accessibleName(root.querySelector('#b')!)).toBe('Close panel')
  })

  it('names a field by the label that wraps or points at it', () => {
    const root = mountHtml(
      '<label>Summary <textarea id="w">typed words</textarea></label>' +
        '<label for="f">Operator</label><input id="f">',
    )
    expect(accessibleName(root.querySelector('#w')!)).toBe('Summary')
    expect(accessibleName(root.querySelector('#f')!)).toBe('Operator')
  })

  it('falls back to the visible text with whitespace collapsed and hidden parts left out', () => {
    const root = mountHtml(
      '<button id="b">\n  Record   <svg aria-hidden="true">icon</svg>decision\n</button>',
    )
    expect(accessibleName(root.querySelector('#b')!)).toBe('Record decision')
  })

  it('is empty for a control that says nothing', () => {
    const root = mountHtml('<button id="b"><svg aria-hidden="true"></svg></button>')
    expect(accessibleName(root.querySelector('#b')!)).toBe('')
  })
})

describe('namesOf', () => {
  it('lists accessible names in document order', () => {
    const root = mountHtml(
      '<ul><li aria-label="first">a</li><li>second</li><li aria-label="third">c</li></ul>',
    )
    expect(namesOf(root.querySelectorAll('li'))).toEqual(['first', 'second', 'third'])
  })
})
