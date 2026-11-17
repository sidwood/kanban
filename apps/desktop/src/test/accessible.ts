// cspell:words spinbutton
// What a user or a screen reader gets from an element: its role and its
// accessible name. Specs locate by test id, then assert these.

const IMPLICIT_ROLES: Record<string, string> = {
  a: 'link',
  article: 'article',
  aside: 'complementary',
  button: 'button',
  dialog: 'dialog',
  form: 'form',
  h1: 'heading',
  h2: 'heading',
  h3: 'heading',
  h4: 'heading',
  h5: 'heading',
  h6: 'heading',
  li: 'listitem',
  main: 'main',
  nav: 'navigation',
  ol: 'list',
  option: 'option',
  section: 'region',
  select: 'combobox',
  table: 'table',
  tbody: 'rowgroup',
  td: 'cell',
  textarea: 'textbox',
  th: 'columnheader',
  thead: 'rowgroup',
  tr: 'row',
  ul: 'list',
}

const INPUT_ROLES: Record<string, string | null> = {
  button: 'button',
  checkbox: 'checkbox',
  hidden: null,
  image: 'button',
  number: 'spinbutton',
  radio: 'radio',
  range: 'slider',
  reset: 'button',
  search: 'searchbox',
  submit: 'button',
}

function collapse(text: string | null | undefined): string {
  return (text ?? '').replace(/\s+/g, ' ').trim()
}

/** The text a user reads in an element, with aria-hidden parts left out. */
function visibleText(element: Element, skip?: Element): string {
  const copy = element.cloneNode(true) as Element
  copy.querySelectorAll('[aria-hidden="true"]').forEach((hidden) => hidden.remove())
  if (skip) {
    const own = [...element.querySelectorAll('*')].indexOf(skip)
    if (own >= 0) copy.querySelectorAll('*')[own]?.remove()
  }
  return collapse(copy.textContent)
}

/** The role a screen reader announces: the explicit one, else the tag's. */
export function roleOf(element: Element): string | null {
  const explicit = element.getAttribute('role')
  if (explicit) return explicit.split(/\s+/)[0] ?? null
  const tag = element.tagName.toLowerCase()
  if (tag === 'input') {
    const role = INPUT_ROLES[(element.getAttribute('type') ?? 'text').toLowerCase()]
    // A type mapped to null is no role on purpose; only an unlisted
    // type falls back to a text box.
    return role !== undefined ? role : 'textbox'
  }
  if (tag === 'a' && !element.hasAttribute('href')) return null
  return IMPLICIT_ROLES[tag] ?? null
}

/** The accessible name: aria-labelledby, aria-label, a label, then the visible text. */
export function accessibleName(element: Element): string {
  const labelledby = element.getAttribute('aria-labelledby')
  if (labelledby) {
    const named = labelledby
      .split(/\s+/)
      .map((id) => document.getElementById(id))
      .filter((target): target is HTMLElement => target !== null)
      .map((target) => visibleText(target))
      .join(' ')
    if (collapse(named)) return collapse(named)
  }
  const label = collapse(element.getAttribute('aria-label'))
  if (label) return label
  const labels = (element as HTMLInputElement).labels
  if (labels && labels.length > 0) {
    return collapse([...labels].map((entry) => visibleText(entry, element)).join(' '))
  }
  return visibleText(element) || collapse(element.getAttribute('title'))
}

/** The accessible names of elements, in the document order they render. */
export function namesOf(elements: Iterable<Element>): string[] {
  return [...elements].map(accessibleName)
}
