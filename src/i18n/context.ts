import { createContext, useContext, useMemo } from 'react';
import { translator, type Language } from './index.ts';

/** Pass the live preference through React rather than moving focus or remounting views on language changes. */
export const DisplayLanguage = createContext<Language>('en');

/** Bind a stable translator to the enclosing workspace language. */
export function useText() {
  const code = useContext(DisplayLanguage);
  return useMemo(() => translator(code), [code]);
}
