import { describe, expect, it } from 'vitest';
import { dockerRequest, formatList, parseList, planImages } from './docker';
import type { JobPlan } from './jobs';

describe('Docker nella UI', () => {
  it('elenchi da campi di testo', () => {
    expect(parseList(' linux/amd64, linux/arm64 linux/amd64 ,')).toEqual([
      'linux/amd64',
      'linux/arm64',
    ]);
    expect(parseList('')).toEqual([]);
    expect(formatList(null)).toBe('');
    expect(formatList(['stable', 'v1'])).toBe('stable, v1');
  });

  it('richiesta di build e push', () => {
    expect(dockerRequest('c:/ws/shop', 'build_push', 'continue_on_error')).toEqual({
      kind: 'docker',
      nodeId: 'c:/ws/shop',
      mode: 'build_push',
      policy: 'continue_on_error',
    });
  });

  it('conta immagini e tag dei soli servizi da eseguire', () => {
    const image = (target: string, refs: string[]) => ({
      target,
      dockerfile: 'Dockerfile',
      context: '.',
      references: refs,
      platforms: [],
      after: [],
    });
    const svc = (id: string, kind: 'run' | 'fail', images: ReturnType<typeof image>[]) => ({
      service: { id, name: id, path: id, project: 'p' },
      currentBranch: 'main',
      dirty: false,
      willStash: false,
      commit: null,
      checks: [],
      images,
      outcome:
        kind === 'run'
          ? { kind: 'run' as const, description: '' }
          : {
              kind: 'fail' as const,
              error: {
                code: 'DOCKER_REGISTRY_NOT_CONFIGURED',
                category: 'DOCKER_PUSH' as const,
                retryable: false,
                message: '',
                suggestion: '',
                detail: null,
                files: [],
                command: null,
                exitCode: null,
                retryAfterMs: null,
                location: null,
              },
            },
    });
    const plan = {
      kind: 'docker_build_push',
      title: 't',
      policy: 'continue_on_error',
      services: [
        svc('a', 'run', [image('a', ['r/a:main-1', 'r/a:latest']), image('a2', ['r/a2:main-1'])]),
        svc('b', 'fail', [image('b', ['r/b:main-1'])]),
      ],
      checks: [],
      warnings: [],
      runnable: 1,
      blocked: null,
    } satisfies JobPlan;
    expect(planImages(plan)).toEqual({ images: 2, references: 3 });
  });
});
