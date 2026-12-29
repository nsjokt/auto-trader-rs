// M78 Assist screen (12-18): only 9 of the full OpenUI set — prompt 36k → 5k chars, markdown, formulas, forms and images left out (the LLM cannot use those paths).
import { createLibrary, createParser } from '@openuidev/react-lang';
import { openuiLibrary } from '@openuidev/react-ui/genui-lib';

export const PICK = ['Stack', 'Card', 'TextContent', 'Callout', 'Table', 'Col', 'BarChart', 'LineChart', 'Series'] as const;

const all = openuiLibrary.components as Record<string, any>;
export const assistLib = createLibrary({ root: 'Stack', components: PICK.map((n) => all[n]) });
export const assistPrompt = () => assistLib.prompt({});
export const parseAssist = (lang: string) => createParser(assistLib.toJSONSchema(), assistLib.root).parse(lang);
