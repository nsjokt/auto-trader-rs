import { describe, expect, it } from 'vitest';
import { sparkPath } from './equity';

describe('sparkPath', () => {
  it('scales min to bottom and max to top', () => {
    expect(sparkPath([1, 3], 10, 10)).toBe('M0.0,10.0L10.0,0.0');
  });
  it('breaks the line at missing values (valuation failed = unknown)', () => {
    expect(sparkPath([1, null, 3], 10, 10)).toBe('M0.0,10.0M10.0,0.0');
  });
  it('needs two points', () => {
    expect(sparkPath([5], 10, 10)).toBe('');
    expect(sparkPath([null, null], 10, 10)).toBe('');
  });
});
