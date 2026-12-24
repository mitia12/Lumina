(async () => {
  const request = (op,...args) => window.__TAURI__.core.invoke('request',{op,args});
  const report = {checks:[],errors:[]};
  const delay = t => new Promise(resolve => setTimeout(resolve, t));
  window.addEventListener('error', e => report.errors.push(String(e.message)));
  window.addEventListener('unhandledrejection', e => report.errors.push(String(e.reason)));
  const test = (ok,name) => {if(!ok) throw Error(name);report.checks.push(name);};
  async function until(fn,name) {
    for(let i=0;i<180;i++){if(fn())return test(true,name);await delay(60);}
    throw Error(name);
  }
  try{
    await until(()=>typeof state!=='undefined' && state.sessionReady,'initialization');
    await until(()=>virtualCards.size>0,'gallery');
    report.initialMs=performance.now();
    report.files=state.media.length;
    report.domNodes=document.querySelectorAll('*').length;
    report.treeNodes=dom.tree.querySelectorAll('.tree-node').length;
    const find=name=>state.media.find(item=>item.name===name);
    const api=window.lumina, dir=state.currentDirectory;
    if(find('img%50.png')){
      if(state.restoreSession) test(state.currentDirectory === state.roots[0].path &&
        expandedTreePaths().has(normalizeComparablePath(dir)), 'restore session');
      const checkFile=find('img%50.png');
      test(checkFile.url.includes('%2550'), 'URL encoding');
      const invalid=await fetch(checkFile.url.split('?')[0]+'?path='+encodeURIComponent(dir+'\\..\\outside.png')).catch(()=>({ok:false}));
      test(!invalid.ok,'outside root denied');
      const high=await fetch(checkFile.thumbnailUrl+'&quality=high');
      test(high.ok && (await high.arrayBuffer()).byteLength>100,'high thumbnail');
      if(!state.mediaFilters.has('image')) toggleMediaFilter('image');
      const startCount=state.media.length;
      toggleMediaFilter('image');
      test(state.media.length===startCount-1,'filter');
      toggleMediaFilter('image');
      if(!isFavorite(checkFile.path)) toggleFavorite(checkFile);
      test(dom.tree.querySelector('.favorite-row')?.dataset.rowPath===checkFile.path,'favorite');
      toggleFavorite(checkFile);
      setAutoplay(true);
      await until(()=>!!dom.grid.querySelector('video')?.src,'visible autoplay');
      setAutoplay(false);
      for (const name of ['img%50.png','movie.webm','album.mp3']){
        const item=find(name);
        const res=await fetch(item.thumbnailUrl);
        const bytes=new Uint8Array(await res.arrayBuffer());
        test(res.ok && bytes[0]===255 && bytes[1]===216,'JPEG '+name);
      }
      const movie=find('movie.webm');
      const partial=await fetch(movie.url,{headers:{Range:'bytes=10-29'}});
      test(partial.status===206 && (await partial.arrayBuffer()).byteLength===20,'range');
      const preview=await fetch(previewUrlFor(movie));
      test(preview.ok && (await preview.arrayBuffer()).byteLength>100,'preview');
      selectMedia(movie);
      const video=dom.preview.querySelector('video');
      await until(()=>video.readyState>=1,'WebView video');
      video.muted=true;
      await video.play();
      video.currentTime=1.2;
      await until(()=>video.currentTime>=1.2 && !video.seeking,'seek');
      video.pause();
      const longMovie=find('long.mp4');
      if(longMovie){
        selectMedia(longMovie);
        const player=dom.preview.querySelector('video');
        player.src=longMovie.url;
        player.load();
        await until(()=>player.readyState>=1 && player.duration>8,'H264');
        player.muted=true;
        player.currentTime=player.duration*0.86;
        await player.play();
        await until(()=>!player.seeking && player.currentTime>=player.duration*0.85,'seek across chunks');
        player.pause();
      }
      selectMedia(find('album.mp3'));
      await until(()=>dom.preview.querySelector('audio')?.readyState>=1,'audio');
      dom.preview.querySelector('audio').muted=true;
      window.dispatchEvent(new KeyboardEvent('keydown',{code:'Space',key:' '}));
      await until(()=>!dom.preview.querySelector('audio').paused,'space');
      window.dispatchEvent(new KeyboardEvent('keydown',{code:'Space',key:' '}));
      await delay(80);
      const note=find('note.md');
      selectMedia(note);
      await until(()=>dom.preview.querySelector('textarea')?.value==='sample','editor');
      const id=Date.now();
      const folder=await api.createFolder(dir,'temporary-'+id);
      const original=await api.createBoard(folder.path,'initial');
      const renamed=await api.renameItem(original.path,'rename-'+id+'.board');
      test(renamed.renamed && renamed.path!==original.path,'rename');
      const relocated=await api.moveItem(renamed.path,dir,dir);
      test(relocated.moved && relocated.item.directory===dir,'move');
      const board=await api.createBoard(dir,'sample-'+id);
      await until(()=>!!find(board.name),'watcher');
      await whiteboard.open(board);
      test(whiteboard.current?.path===board.path,'open board');
      whiteboard.addNote({x:10,y:15});
      await whiteboard.attach([movie.path],{x:240,y:160});
      whiteboard.undo(false);
      test(whiteboard.data.nodes.length===1,'undo');
      whiteboard.undo(true);
      test(whiteboard.data.nodes.length===2,'redo');
      await whiteboard.save();
      const saved=await api.readBoard(board.path);
      test(saved.data.nodes.length===2 && Object.values(saved.attachments)[0]?.url===movie.url,'save board + attachment');
      await whiteboard.close();
      const recursive=await api.getMedia(dir,true);
      test(recursive.some(x=>x.relativeDirectory==='nested'),'recursive');
      state.restoreSession=true;
      await persistSession();
    }
    if (state.media.length>1000 && state.media[0]?.kind==='image') {
      await until(()=>virtualCards.get(0)?.querySelector('img')?.naturalWidth>0,'first image');
      report.imageMs=performance.now();
    }
    if(state.media.length>1000){
      const scrollStart=performance.now();
      dom.tree.scrollTop=dom.tree.scrollHeight;
      dom.galleryScroll.scrollTop=dom.galleryScroll.scrollHeight;
      await delay(15);
      test(dom.tree.querySelectorAll('.tree-node').length<120,'virtual tree');
      const last=state.media.at(-1);
      report.layout={...state.virtual,top:dom.galleryScroll.scrollTop,height:dom.galleryScroll.scrollHeight,viewport:dom.galleryScroll.clientHeight,last:last.name,requestId:state.requestId};
      await until(()=>[...virtualCards.values()].some(e=>e.dataset.path===last.path),'scroll to last card');
      report.scrollMs=performance.now()-scrollStart;
      if(last.kind==='image') {
        await until(()=>virtualCards.get(state.media.length-1)?.querySelector('img')?.naturalWidth>0,'last image');
      }
      report.lastVisibleMs=performance.now()-scrollStart;
      await until(()=>[...dom.tree.querySelectorAll('.tree-row')].some(e=>e.dataset.rowPath===last.path),'scroll to last row');
    }
    report.ok=!report.errors.length;
  } catch (e) {
    report.failure = String(e);
    report.stack = e.stack;
    report.toasts = document.querySelector('#toast-region')?.textContent;
    if (typeof state !== 'undefined') {
      report.atFailure = {
        visibility: document.visibilityState,
        focus: document.hasFocus(),
        selected: state.selected?.name,
        status: dom.preview.querySelector('.text-editor-status')?.textContent,
        top: dom.galleryScroll.scrollTop,
        first: state.virtual.start,
        end: state.virtual.end,
        cardCount: virtualCards.size
      };
    }
  }
  await request('test',report);
  await request('exit');
})();
