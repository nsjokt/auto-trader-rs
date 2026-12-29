/** In a browser with storage blocked (cookies blocked, privacy mode) merely touching localStorage throws — even if nothing can be saved, screens and buttons must still work. Screen code uses this instead of localStorage (a test enforces it). */
export const store = {
  getItem: (k: string): string | null => { try { return localStorage.getItem(k); } catch { return null; } },
  setItem: (k: string, v: string) => { try { localStorage.setItem(k, v); } catch { /* kept for this page view only */ } },
  removeItem: (k: string) => { try { localStorage.removeItem(k); } catch { /* same as absent */ } },
};
