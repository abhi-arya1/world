// Called through CDP Runtime.evaluate. Only a null result is retryable.
((selector, op) => {
    if (op !== 'wait' && !document.hasFocus()) return null;
    let nodes;
    try { nodes = document.querySelectorAll(selector); }
    catch (_) { return 'invalid selector'; }
    if (nodes.length > 1) return 'ambiguous selector';
    const el = nodes[0];
    if (!el) return null;
    // Styled checkboxes/radios often hide or overlay the native input behind a <label>.
    const toggle = op === 'click' && el.matches('input[type=checkbox],input[type=radio]');
    if (!el.checkVisibility({opacityProperty:!toggle,visibilityProperty:true})) return null;
    if (op === 'wait') return el.getClientRects().length ? true : null;
    if (el.matches(':disabled,[aria-disabled="true"]')) return null;
    el.scrollIntoView({block:'center',inline:'center',behavior:'instant'});
    const r = el.getBoundingClientRect(), x = r.left+r.width/2, y = r.top+r.height/2;
    if (!r.width || !r.height) return null;
    const hit = document.elementFromPoint(x, y);
    const labelHit = toggle && hit && (
        (el.labels && Array.from(el.labels).some(l => l.contains(hit))) ||
        (hit.closest && hit.closest('label') && hit.closest('label').control === el)
    );
    if (!el.contains(hit) && !labelHit) return null;
    if (op === 'click') return {x,y};
    const editable = !!el.isContentEditable;
    if (!editable && (!el.matches('textarea,input') || el.readOnly ||
        (el.tagName === 'INPUT' && !['text','search','tel','email','url','password','number','date','time'].includes(el.type))))
        return 'expected an editable text field';
    el.focus();
    if (editable) {
        const sel = typeof window !== 'undefined' && window.getSelection ? window.getSelection() : null;
        if (sel && sel.selectAllChildren) sel.selectAllChildren(el);
    } else if (typeof el.select === 'function') {
        try { el.select(); } catch (_) {}
    }
    if (!document.hasFocus() || (document.activeElement !== el && !el.contains(document.activeElement))) return 'field lost focus';
    return true;
})
