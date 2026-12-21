(() => {
  if (window.__wick && window.__wick.version === 4) return;
  const wick = { version: 4, ids: new WeakMap(), elements: new Map(), next: 1 };
  window.__wick = wick;
  const INLINE = new Set(['A', 'ABBR', 'B', 'BDI', 'BDO', 'CITE', 'CODE', 'DATA', 'DFN', 'EM',
    'FONT', 'I', 'KBD', 'MARK', 'Q', 'S', 'SAMP', 'SMALL', 'SPAN', 'STRONG', 'SUB', 'SUP',
    'TIME', 'U', 'VAR', 'LABEL', 'IMG', 'BR', 'WBR']);
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'META', 'LINK',
    'OPTION', 'DATALIST', 'svg', 'SVG', 'CANVAS', 'VIDEO', 'AUDIO', 'MAP', 'OBJECT']);
  const ROLES = new Set(['button', 'link', 'checkbox', 'radio', 'tab', 'menuitem',
    'menuitemcheckbox', 'menuitemradio', 'option', 'switch', 'combobox', 'textbox',
    'searchbox', 'slider', 'spinbutton', 'treeitem', 'listbox']);
  const TYPING = new Set(['textbox', 'searchbox', 'spinbutton', 'combobox']);
  const CAPTCHA = /recaptcha|hcaptcha|challenges\.cloudflare\.com|turnstile|arkoselabs|funcaptcha|captcha/i;
  const BLOCKED = /^(just a moment|attention required|verify you are human|are you a robot|access denied)/i;
  const squash = (text) => (text || '').replace(/\s+/g, ' ').trim();
  const clip = (text, limit) => text.length > limit ? text.slice(0, limit - 1) + '…' : text;
  const quote = (text) => JSON.stringify(text);

  const refOf = (element) => {
    let ref = wick.ids.get(element);
    if (!ref) {
      ref = 'e' + wick.next++;
      wick.ids.set(element, ref);
      wick.elements.set(ref, new WeakRef(element));
    }
    return ref;
  };
  wick.find = (ref) => {
    const weak = wick.elements.get(ref);
    const element = weak && weak.deref();
    return element && element.isConnected ? element : null;
  };

  const roleOf = (element, pointerAbove) => {
    const explicit = (element.getAttribute('role') || '').split(' ')[0];
    if (ROLES.has(explicit)) return explicit;
    switch (element.tagName) {
      case 'A': return element.hasAttribute('href') ? 'link' : null;
      case 'BUTTON': case 'SUMMARY': return 'button';
      case 'SELECT': return element.multiple ? 'listbox' : 'combobox';
      case 'TEXTAREA': return 'textbox';
      case 'INPUT': {
        const type = (element.type || 'text').toLowerCase();
        if (type === 'hidden') return null;
        if (['button', 'submit', 'reset', 'image'].includes(type)) return 'button';
        if (type === 'checkbox' || type === 'radio') return type;
        if (type === 'range') return 'slider';
        if (type === 'file') return 'file';
        if (type === 'search') return 'searchbox';
        if (type === 'number') return 'spinbutton';
        return 'textbox';
      }
    }
    if (element.isContentEditable && !(element.parentElement && element.parentElement.isContentEditable)) {
      return 'textbox';
    }
    if (element.hasAttribute('onclick')) return 'button';
    if (!pointerAbove && element.tagName !== 'BODY' && pointer(element)) return 'clickable';
    return null;
  };
  const pointer = (element) => getComputedStyle(element).cursor === 'pointer';

  const labelText = (label) => {
    if (!label.querySelector('select, textarea, input')) return label.innerText;
    const copy = label.cloneNode(true);
    copy.querySelectorAll('select, textarea, input').forEach((control) => control.remove());
    return copy.textContent;
  };

  const nameOf = (element, role) => {
    const label = element.getAttribute('aria-label');
    if (label && label.trim()) return squash(label);
    const labelledBy = element.getAttribute('aria-labelledby');
    if (labelledBy) {
      const text = labelledBy.split(/\s+/)
        .map((id) => { const found = document.getElementById(id); return found ? found.innerText : ''; })
        .join(' ');
      if (squash(text)) return squash(text);
    }
    if (element.labels && element.labels.length) {
      const text = squash(Array.from(element.labels).map(labelText).join(' '));
      if (text) return text;
    }
    if (TYPING.has(role) || role === 'file') {
      const hint = element.getAttribute('placeholder') || element.getAttribute('title') || element.getAttribute('name');
      if (hint) return squash(hint);
    }
    if (element.tagName === 'INPUT' && element.value) return squash(element.value);
    if (element.tagName !== 'SELECT' && !TYPING.has(role)) {
      const text = squash(element.innerText || element.textContent);
      if (text) return text;
    }
    const image = element.querySelector && element.querySelector('img[alt]');
    if (image && squash(image.alt)) return squash(image.alt);
    return squash(element.getAttribute('title') || element.getAttribute('alt') || '');
  };

  const stateOf = (element, role) => {
    const parts = [];
    const tag = element.tagName;
    if (TYPING.has(role) && tag !== 'SELECT') {
      const type = (element.type || '').toLowerCase();
      if (type && !['text', 'search', 'textarea', 'number'].includes(type)) parts.push('type=' + type);
      const value = tag === 'INPUT' || tag === 'TEXTAREA' ? element.value : element.innerText;
      parts.push('value=' + (type === 'password' && value ? '"•••"' : quote(clip(squash(value), 80))));
    }
    if (tag === 'SELECT') {
      const chosen = Array.from(element.selectedOptions).map((option) => squash(option.text));
      parts.push('value=' + quote(clip(chosen.join(', '), 60)));
      const options = Array.from(element.options).map((option) => squash(option.text)).filter(Boolean);
      const shown = options.slice(0, 6).map((option) => clip(option, 30)).join(' | ');
      parts.push('options: ' + shown + (options.length > 6 ? ' (+' + (options.length - 6) + ' more)' : ''));
    }
    if (role === 'checkbox' || role === 'radio' || role === 'switch') {
      const checked = 'checked' in element && tag === 'INPUT' ? element.checked : element.getAttribute('aria-checked') === 'true';
      parts.push(checked ? 'checked' : 'unchecked');
    }
    if (role === 'file' && element.files && element.files.length) {
      parts.push('files=' + quote(Array.from(element.files).map((file) => file.name).join(', ')));
    }
    const expanded = element.getAttribute('aria-expanded');
    if (expanded) parts.push(expanded === 'true' ? 'expanded' : 'collapsed');
    if (element.getAttribute('aria-selected') === 'true') parts.push('selected');
    if (element.disabled || element.getAttribute('aria-disabled') === 'true') parts.push('disabled');
    if (element.required) parts.push('required');
    const invalid = (element.matches && element.matches(':user-invalid')) || element.getAttribute('aria-invalid') === 'true';
    if (invalid) parts.push('invalid' + (element.validationMessage ? ': ' + quote(element.validationMessage) : ''));
    return parts.join(' ');
  };

  const shown = (element, role) => {
    if (!element.checkVisibility) return true;
    const loose = role === 'checkbox' || role === 'radio';
    if (element.checkVisibility({ checkOpacity: !loose, checkVisibilityCSS: true })) return true;
    return getComputedStyle(element).display === 'contents';
  };

  const modalRoot = () => {
    const candidates = Array.from(document.querySelectorAll('dialog[open], [aria-modal="true"], [role="alertdialog"]'));
    const open = candidates.filter((element) => {
      if (element.tagName === 'DIALOG' && !element.matches(':modal')) return false;
      const rect = element.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0 && element.checkVisibility({ checkVisibilityCSS: true });
    });
    return open.length ? open[open.length - 1] : null;
  };

  wick.snapshot = () => {
    const height = innerHeight;
    const lines = [];
    const notes = [];
    let buffer = '';
    let bufferElement = null;
    let bufferTop = 0;
    let lastHref = '';
    let lastHrefLine = -10;
    const place = (element, top) => {
      const rect = element.getBoundingClientRect();
      const start = rect.top + top;
      if (rect.bottom + top <= 0) return -1;
      if (start >= height) return 1;
      return 0;
    };
    const push = (text, element, top) => lines.push({ text, at: place(element, top) });
    const flush = () => {
      const text = squash(buffer);
      if (/[\p{L}\p{N}]/u.test(text) && bufferElement) push(clip(text, 200), bufferElement, bufferTop);
      buffer = '';
      bufferElement = null;
    };
    const walkFrame = (frame, context) => {
      let inner = null;
      try { inner = frame.contentDocument; } catch (error) { inner = null; }
      const rect = frame.getBoundingClientRect();
      const source = frame.src || '';
      if (CAPTCHA.test(source) || CAPTCHA.test(frame.title || '')) notes.push('captcha');
      if (inner && inner.body) {
        walk(inner.body, { ...context, top: context.top + rect.top + frame.clientTop });
      } else if (rect.width > 60 && rect.height > 40) {
        let host = '';
        try { host = new URL(source).host; } catch (error) { host = ''; }
        flush();
        push('frame from ' + (host || 'another page') + ' (not readable)', frame, context.top);
      }
    };
    const walkChildren = (node, context) => {
      const root = node.shadowRoot || node;
      for (const child of root.childNodes) walk(child, context);
      if (node.tagName === 'SLOT') for (const child of node.assignedNodes()) walk(child, context);
    };
    const walk = (node, context) => {
      if (node.nodeType === 3) {
        if (context.quiet) return;
        if (!bufferElement) { bufferElement = node.parentElement; bufferTop = context.top; }
        buffer += node.nodeValue;
        return;
      }
      if (node.nodeType !== 1 || SKIP.has(node.tagName)) return;
      const element = node;
      if (element.tagName === 'IFRAME' || element.tagName === 'FRAME') return walkFrame(element, context);
      if (element.getAttribute('aria-hidden') === 'true') return;
      const role = context.inside ? null : roleOf(element, context.pointer);
      if (!shown(element, role)) return;
      if (element.tagName === 'BR') { buffer += ' '; return; }
      const block = !INLINE.has(element.tagName);
      if (block || role) flush();
      if (typeof element.className === 'string' && CAPTCHA.test(element.className)) notes.push('captcha');
      if (role === 'link' && element.href && element.href === lastHref && lines.length - lastHrefLine <= 3) {
        return;
      }
      if (role) {
        if (role === 'link') { lastHref = element.href; lastHrefLine = lines.length; }
        const name = clip(nameOf(element, role), 80);
        const state = stateOf(element, role);
        const text = context.prefix + '[' + refOf(element) + '] ' + role + ' ' + quote(name) + (state ? ' ' + state : '');
        push(text, element, context.top);
        walkChildren(element, { ...context, quiet: true, inside: role !== 'clickable', pointer: true });
        return;
      }
      const level = /^H([1-6])$/.exec(element.tagName);
      if (level || element.getAttribute('role') === 'heading') {
        const prefix = '#'.repeat(level ? Number(level[1]) : 2) + ' ';
        if (element.querySelector('a[href], button, input, select, textarea, [role="button"], [role="link"]')) {
          walkChildren(element, { ...context, quiet: true, prefix });
        } else if (!context.quiet) {
          const text = clip(squash(element.innerText), 120);
          if (text) push(prefix + text, element, context.top);
        }
        return;
      }
      if (element.tagName === 'TR' && !context.quiet) {
        const cells = Array.from(element.cells).map((cell) => clip(squash(cell.innerText), 40));
        if (cells.some(Boolean)) push('| ' + cells.join(' | ') + ' |', element, context.top);
        walkChildren(element, { ...context, quiet: true });
        return;
      }
      const quiet = context.quiet || (element.tagName === 'LABEL' && element.control != null);
      const pointerHere = context.pointer || (block && pointer(element));
      walkChildren(element, { ...context, quiet, pointer: pointerHere });
      if (block) flush();
    };
    const modal = modalRoot();
    if (modal) notes.push('modal');
    if (BLOCKED.test(document.title)) notes.push('captcha');
    const start = { quiet: false, inside: false, pointer: false, prefix: '', top: 0 };
    walk(modal || document.body || document.documentElement, start);
    flush();
    const deduplicated = lines.filter((line, index) => index === 0 || line.text !== lines[index - 1].text);
    return { lines: deduplicated, notes: Array.from(new Set(notes)), url: location.href, title: document.title, next: wick.next };
  };

  wick.point = (ref) => {
    let element = wick.find(ref);
    if (!element) return { error: 'gone' };
    let rect = element.getBoundingClientRect();
    const hidden = rect.width < 2 || rect.height < 2 || getComputedStyle(element).opacity === '0';
    if (hidden && element.labels && element.labels[0]) element = element.labels[0];
    rect = element.getBoundingClientRect();
    const view = element.ownerDocument.defaultView;
    if (rect.top < 0 || rect.bottom > view.innerHeight || rect.left < 0 || rect.right > view.innerWidth) {
      element.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
      rect = element.getBoundingClientRect();
    }
    let x = rect.left + rect.width / 2;
    let y = rect.top + rect.height / 2;
    let frameView = view;
    while (frameView.frameElement) {
      const frame = frameView.frameElement.getBoundingClientRect();
      x += frame.left + frameView.frameElement.clientLeft;
      y += frame.top + frameView.frameElement.clientTop;
      frameView = frameView.parent;
    }
    const hit = element.ownerDocument.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2);
    let covered = '';
    if (hit && hit !== element && !element.contains(hit) && !hit.contains(element)) {
      const words = clip(squash(hit.innerText || hit.getAttribute('aria-label') || ''), 50);
      covered = hit.tagName.toLowerCase() + (words ? ' ' + quote(words) : '');
    }
    return { x, y, covered };
  };

  wick.describe = (ref) => {
    const element = ref ? wick.find(ref) : wick.field();
    if (!element) return null;
    const role = roleOf(element, false) || element.tagName.toLowerCase();
    const form = element.form || (element.closest && element.closest('form'));
    const type = (element.type || '').toLowerCase();
    const submits = role === 'button' && form != null && (element.tagName !== 'BUTTON' || type === 'submit' || type === '')
      && type !== 'reset' && type !== 'button';
    const link = element.closest && element.closest('a[href]');
    let href = '';
    try { href = link ? new URL(link.href, location.href).href : ''; } catch (error) { href = ''; }
    const download = link != null && (link.hasAttribute('download') || /\.(zip|pdf|dmg|exe|msi|pkg|tar|gz|tgz|7z|rar|csv|xlsx?|docx?|iso|apk|deb|rpm)(\?|$)/i.test(href));
    const fields = [];
    if (form) {
      for (const field of form.elements) {
        const fieldRole = roleOf(field, true);
        if (!TYPING.has(fieldRole) && fieldRole !== 'checkbox' && fieldRole !== 'radio') continue;
        if ((fieldRole === 'checkbox' || fieldRole === 'radio') && !field.checked) continue;
        const value = field.tagName === 'SELECT' ? squash(field.selectedOptions[0] ? field.selectedOptions[0].text : '') : field.value;
        if (!value) continue;
        fields.push([clip(nameOf(field, fieldRole), 40), clip(value, 80), (field.type || '') === 'password']);
      }
    }
    return { role, name: clip(nameOf(element, role), 60), submits, form: form != null, typing: TYPING.has(role), href, download, fields, secret: type === 'password', file: type === 'file', host: location.host };
  };

  wick.field = () => {
    const active = document.activeElement;
    if (active && active !== document.body && TYPING.has(roleOf(active, true))) return active;
    const fields = Array.from(document.querySelectorAll('input, textarea, [contenteditable="true"]'));
    return fields.find((field) => TYPING.has(roleOf(field, true)) && shown(field, 'textbox')
      && field.getBoundingClientRect().width > 0) || null;
  };

  wick.focus = (ref) => {
    const element = ref ? wick.find(ref) : wick.field();
    if (!element) return { error: 'gone' };
    element.scrollIntoView({ block: 'center', behavior: 'instant' });
    element.focus();
    if (element.tagName === 'INPUT' || element.tagName === 'TEXTAREA') {
      try { element.select(); } catch (error) { element.value = ''; }
    } else if (element.isContentEditable) {
      const range = document.createRange();
      range.selectNodeContents(element);
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
    }
    const type = (element.type || '').toLowerCase();
    const kind = element.tagName === 'SELECT' ? 'select'
      : type === 'file' ? 'file'
      : type === 'checkbox' || type === 'radio' ? 'toggle'
      : element.tagName === 'INPUT' || element.tagName === 'TEXTAREA' || element.isContentEditable ? 'text' : 'other';
    return { kind, focused: element.ownerDocument.activeElement === element };
  };

  wick.choose = (ref, wanted) => {
    const element = wick.find(ref);
    if (!element) return { error: 'gone' };
    if (element.tagName !== 'SELECT') return { error: 'not a select' };
    const options = Array.from(element.options);
    const plain = (text) => squash(text).toLowerCase();
    const target = plain(wanted);
    const option = options.find((item) => plain(item.text) === target)
      || options.find((item) => plain(item.value) === target)
      || options.find((item) => plain(item.text).includes(target));
    if (!option) return { error: 'no option', options: options.map((item) => squash(item.text)).slice(0, 40) };
    option.selected = true;
    element.dispatchEvent(new Event('input', { bubbles: true }));
    element.dispatchEvent(new Event('change', { bubbles: true }));
    return { chosen: squash(option.text) };
  };

  wick.quiet = (quietFor, limit) => new Promise((resolve) => {
    let last = performance.now();
    const started = last;
    const observer = new MutationObserver(() => { last = performance.now(); });
    observer.observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
    const tick = () => {
      const now = performance.now();
      if ((now - last >= quietFor && document.readyState !== 'loading') || now - started >= limit) {
        observer.disconnect();
        resolve(true);
      } else {
        setTimeout(tick, 50);
      }
    };
    setTimeout(tick, 50);
  });
})();
