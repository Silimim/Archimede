import { describe, expect, it } from 'vitest';
import { settle } from './motion';

describe('settle', () => {
  it('distingue animazione finita e interrotta senza rifiutare', async () => {
    await expect(settle(Promise.resolve())).resolves.toBe(true);
    await expect(settle(Promise.reject(new Error('Aborted')))).resolves.toBe(false);
  });
});
