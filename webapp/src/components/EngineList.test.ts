import { expect, it } from 'vitest';
import { BAD } from './EngineList';

it('marks only what does not match, is old or failed', () => {
  expect(['ok', 'none', 'wait', 'unsupported', 'bad', 'stale', 'error'].filter(BAD)).toEqual(['bad', 'stale', 'error']);
});
