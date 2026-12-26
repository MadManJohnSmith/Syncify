/**
 * C-55: arrows, Home and End move between the tabs of a `.view-tabs` strip and
 * select the one they land on. Bind it to the element with `role="tablist"`.
 */
export function onViewTabsKeydown(event: KeyboardEvent): void {
  const list = event.currentTarget as HTMLElement
  const tabs = Array.from(list.querySelectorAll<HTMLElement>('[role="tab"]:not(:disabled)'))
  const current = tabs.indexOf(event.target as HTMLElement)
  if (current === -1) return
  const last = tabs.length - 1
  let next: number
  if (event.key === 'ArrowRight') next = current === last ? 0 : current + 1
  else if (event.key === 'ArrowLeft') next = current === 0 ? last : current - 1
  else if (event.key === 'Home') next = 0
  else if (event.key === 'End') next = last
  else return
  event.preventDefault()
  tabs[next].focus()
  tabs[next].click()
}
