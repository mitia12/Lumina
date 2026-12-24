// File leaves have fixed height. Folder rows stay in the DOM to preserve their
// expansion state. A directory with 50,000 photos only mounts the visible slice.
function populateTree(container, entries, depth) {
  const split = entries.findIndex(item => item.kind !== 'directory');
  const virtual = split >= 0 && entries.length - split > 100;
  const frag = document.createDocumentFragment();
  for (let i=0; i < (virtual ? split : entries.length); ++i) {
    frag.append(createTreeNode(entries[i], depth));
  }
  if (virtual) {
    const space = document.createElement('div');
    space.className = 'file-space';
    space.style.height = (entries.length - split) * 34 + 'px';
    space.style.position = 'relative';
    frag.append(space);
    treeLists.set(space, {files:entries.slice(split), depth, nodes:new Map()});
  }
  container.replaceChildren(frag);
  scheduleTreePaint();
}
let treeFrame;
function scheduleTreePaint() {
  if (treeFrame) return;
  treeFrame = requestAnimationFrame(() => {
    treeFrame = 0;
    const viewport = dom.tree.getBoundingClientRect();
    const slices = [];
    for (const [space, list] of treeLists) {
      if (!space.isConnected) { treeLists.delete(space); continue; }
      const rect = space.getBoundingClientRect();
      const start = Math.max(0, Math.floor((viewport.top - rect.top) / 34) - 8);
      const end = rect.height ? Math.min(list.files.length, Math.ceil((viewport.bottom - rect.top) / 34) + 8) : 0;
      slices.push({space, list, start, end});
    }
    for (const {space, list, start, end} of slices) {
      for (const [i,node] of list.nodes) {
        if (i < start || i >= end) {node.remove(); list.nodes.delete(i);}
      }
      const frag = document.createDocumentFragment();
      for (let i=start; i<end; ++i) {
        if (list.nodes.has(i)) continue;
        const node = createTreeNode(list.files[i],list.depth);
        node.style.cssText = 'position:absolute;left:0;right:0;top:' + (i*34) + 'px';
        list.nodes.set(i,node);
        frag.append(node);
      }
      if (frag.childElementCount) space.append(frag);
    }
  });
}
dom.tree.addEventListener('scroll', scheduleTreePaint, {passive:true});
new ResizeObserver(scheduleTreePaint).observe(dom.tree);
new MutationObserver(records => {
  if (records.some(r => !r.target.closest('.file-space'))) scheduleTreePaint();
}).observe(dom.tree, {subtree:true, childList:true, attributes:true, attributeFilter:['class']});

// WebView2 uses its native drop target for Explorer files. Pointer capture
// keeps internal moves and board attachments independent of that drop target.
function bindPointerDrag(element) {
  element.addEventListener('pointerdown', start => {
    if (start.button !== 0 || !start.isPrimary || start.target.closest('button,input,textarea') || state.moveInProgress) return;
    let active = false, previous = null;
    const dataTransfer = new DataTransfer();
    const send = (target, type, e, relatedTarget) => target?.dispatchEvent(new DragEvent(type, {
      bubbles:true, cancelable:true, clientX:e.clientX, clientY:e.clientY, dataTransfer, relatedTarget
    }));
    const end = e => {
      window.removeEventListener('pointermove', move, true);
      window.removeEventListener('pointerup', end, true);
      window.removeEventListener('pointercancel', end, true);
      window.removeEventListener('keydown', escape, true);
      if (!active) return;
      if (element.hasPointerCapture(start.pointerId)) element.releasePointerCapture(start.pointerId);
      if (e.type === 'pointerup' && !state.externalDragStarted) send(document.elementFromPoint(e.clientX,e.clientY),'drop',e);
      if (previous) send(previous, 'dragleave', e);
      send(element,'dragend',e);
      const prevent = click => {click.preventDefault(); click.stopImmediatePropagation();};
      window.addEventListener('click',prevent,{once:true,capture:true});
      setTimeout(() => window.removeEventListener('click',prevent,true),100);
    };
    const escape = e => { if (e.key === 'Escape') end(e); };
    const move = e => {
      if (e.pointerId !== start.pointerId) return;
      if (!active) {
        if (Math.hypot(e.clientX-start.clientX,e.clientY-start.clientY)<5) return;
        if (!element.isConnected || !send(element,'dragstart',start)) return end(e);
        active = true;
        element.setPointerCapture(start.pointerId);
      }
      const target = document.elementFromPoint(e.clientX,e.clientY);
      if (target !== previous) {
        send(previous,'dragleave',e,target);
        send(target,'dragenter',e,previous);
        previous = target;
      }
      if (target) send(target,'dragover',e);
      if (!target || e.clientX < 2 || e.clientY < 2 || e.clientX > innerWidth-2 || e.clientY > innerHeight-2)
        beginExternalDragAtWindowEdge();
      if (state.externalDragStarted) end(e);
    };
    window.addEventListener('pointermove', move, true);
    window.addEventListener('pointerup', end, true);
    window.addEventListener('pointercancel', end, true);
    window.addEventListener('keydown', escape, true);
  });
}

function dropTarget(x, y) {
  const el = document.elementFromPoint(x / devicePixelRatio, y / devicePixelRatio);
  const row = el?.closest('.tree-row[data-kind="directory"]');
  if (row) return {node:row, path:row.dataset.rowPath};
  if (dom.tree.contains(el)) return {node:dom.tree,path:state.root?.path};
  if (dom.galleryScroll.contains(el)) return {node:dom.galleryScroll,path:state.currentDirectory};
  return {};
}
window.lumina.onHover(position => {
  clearExternalDropTargets();
  if (!position || state.externalDragStarted || state.moveInProgress) return;
  const {node,path} = dropTarget(position.x,position.y);
  if (path) node.classList.add('external-drop-target');
});
window.lumina.onDrop(({paths,x,y}) => {
  if (state.externalDragStarted || state.moveInProgress) return;
  const {path:destination} = dropTarget(x,y);
  clearExternalDropTargets();
  if (destination) void importExternalFilesToDirectory(paths, destination);
  else if (!state.currentDirectory) showToast('Сначала откройте папку в Lumina', 'error');
});

