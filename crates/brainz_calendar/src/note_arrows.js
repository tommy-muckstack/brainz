// Use the note's inline model so the replacement participates in undo and Markdown export.
window.addEventListener('beforeinput', event => {
  if (event.inputType !== 'insertText' || event.data !== '>' || event.isComposing ||
      !event.cancelable || event.defaultPrevented) return;
  const selection = window.getSelection();
  if (!selection?.isCollapsed || !event.target.contains(selection.anchorNode)) return;
  const root = selection.anchorNode?.parentElement?.closest('[data-v-root]');
  const editor = root?.inlineEditor;
  if (!editor || editor.isReadonly || root.closest('affine-code')) return;
  const range = editor.getInlineRange();
  if (!range || range.length || !range.index) return;
  const index = range.index - 1;
  const text = editor.yTextString;
  if (text[index] !== '-' || text[index - 1] === '-') return;
  const hyphen = { index, length: 1 };
  const format = editor.getFormat(hyphen);
  if (format.code || format.link) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  editor.insertText(hyphen, '→', format);
  editor.setInlineRange({ index: range.index, length: 0 });
}, true);
