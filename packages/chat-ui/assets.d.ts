/** Ordered list of original scripts, stylesheets and their license. */
export const chatAssets: readonly string[];
/** Expand the chat template with local asset references. */
export function renderChatPage(template: string, options?: {
  uri?: (name: string) => string; nonce?: string; cspSource?: string;
}): string;
