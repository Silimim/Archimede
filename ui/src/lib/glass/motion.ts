/**
 * `Spring.set()` di Svelte restituisce una promessa che viene rifiutata ("Aborted") quando
 * un nuovo `set()` interrompe l'animazione in corso: è il comportamento normale, non un
 * errore. `settle` la trasforma in `true` (animazione finita) o `false` (interrotta).
 */
export function settle(animation: Promise<unknown>): Promise<boolean> {
  return animation.then(
    () => true,
    () => false,
  );
}
