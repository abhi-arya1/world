// Called through CDP Runtime.evaluate. Only a null result is retryable.
((selector, op) => {
    if (op !== 'wait' && !document.hasFocus()) return null;
    let nodes;
    try { nodes = document.querySelectorAll(selector); }
    catch (_) { return 'invalid selector'; }
    if (nodes.length > 1) return 'ambiguous selector';
    const el = nodes[0];
    if (!el) return null;
    // Styled checkboxes often overlay a transparent, pointer-active native input.
    const toggle = op === 'click' && el.matches('input[type=checkbox],input[type=radio]');
    if (!el.checkVisibility({opacityProperty:!toggle,visibilityProperty:true})) return null;
    if (op === 'wait') return el.getClientRects().length ? true : null;
    if (el.matches(':disabled,[aria-disabled="true"]')) return null;
    el.scrollIntoView({block:'nearest',inline:'nearest',behavior:'instant'});
    const r = el.getBoundingClientRect(), x = r.left+r.width/2, y = r.top+r.height/2;
    if (!r.width || !r.height || !el.contains(document.elementFromPoint(x,y))) return null;
    if (op === 'click') return {x,y};
    if (!el.matches('textarea,input') || el.readOnly ||
        (el.tagName === 'INPUT' && !['text','search','tel','email','url','password'].includes(el.type)))
        return 'expected an editable text field';
    el.focus();
    el.select();
    if (!document.hasFocus() || document.activeElement !== el) return 'field lost focus';
    return true;
})
