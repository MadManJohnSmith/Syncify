/**
 * #801: la fila de cuenta es compacta; cifras, avisos y acciones viven en el
 * modal de detalles, que se teletransporta a `document.body`.
 */
import { DOMWrapper, flushPromises, type VueWrapper } from '@vue/test-utils'

const DIALOG = '[data-testid="account-details-dialog"]'

/** Abre el modal de detalles de una cuenta y devuelve su contenedor. */
export async function openAccountDetails(wrapper: VueWrapper, accountId: number): Promise<DOMWrapper<Element>> {
  const trigger = wrapper.find(`[data-testid="account-details-${accountId}"]`)
  if (!trigger.exists()) throw new Error(`No hay botón de detalles para la cuenta ${accountId}`)
  await trigger.trigger('click')
  await flushPromises()
  return currentAccountDetails()
}

/** El modal de detalles abierto (o un wrapper vacío si no hay ninguno). */
export function currentAccountDetails(): DOMWrapper<Element> {
  return new DOMWrapper(document.body.querySelector(DIALOG))
}
