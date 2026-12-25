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
      await until(()=>!!virtualCards.get(state.media.indexOf(checkFile)), 'viewer card');
      const card=virtualCards.get(state.media.indexOf(checkFile));
      test(typeof navigator.clipboard?.writeText==='function','text clipboard available');
      const rightClick=element=>element.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true}));
      async function checkCopyFile(element,expected,name) {
        let copied;
        const previous=state.hasCopiedItems;
        window.lumina={...api,copyItems:async (paths,fileOnly)=>{
          copied={paths,fileOnly};
          return {count:paths.length,external:true};
        }};
        try {
          rightClick(element);
          const rect=dom.contextCopyFile.getBoundingClientRect();
          const target=document.elementFromPoint(rect.left+rect.width/2,rect.top+rect.height/2);
          test(dom.contextCopyFile.contains(target),name+' menu accessible');
          target.click();
          await until(()=>copied?.fileOnly && copied.paths.length===1 && copied.paths[0]===expected
            && dom.contextMenu.classList.contains('hidden'),name);
        } finally {
          window.lumina=api;
          state.hasCopiedItems=previous;
        }
      }
      function checkCopyPath(element,expected,name) {
        let copiedPath;
        navigator.clipboard.writeText=async text=>{copiedPath=text;};
        try {
          rightClick(element);
          const rect=dom.contextCopyPath.getBoundingClientRect();
          const target=document.elementFromPoint(rect.left+rect.width/2,rect.top+rect.height/2);
          test(dom.contextCopyPath.contains(target),name+' menu accessible');
          target.click();
          test(copiedPath===expected && dom.contextMenu.classList.contains('hidden'),name);
        } finally {
          delete navigator.clipboard.writeText;
        }
      }
      checkCopyPath(card,dir+'\\img%50.png','copy local path');
      const doubleClick=element=>element.dispatchEvent(new MouseEvent('dblclick',{bubbles:true,cancelable:true}));
      const press=key=>window.dispatchEvent(new KeyboardEvent('keydown',{key,cancelable:true}));
      card.click();
      test(!viewer.dialog.open && state.selected.path===checkFile.path,'single click preview');
      doubleClick(card.querySelector('img'));
      await until(()=>viewer.dialog.open && viewer.stage.querySelector('img')?.naturalWidth>0,'large image');
      test(viewer.stage.querySelector('img').src===checkFile.url && viewer.stage.clientWidth>card.clientWidth,'viewer original');
      const bounds=viewer.stage.getBoundingClientRect();
      const clickAt=(x,y)=>document.elementFromPoint(x,y).click();
      clickAt(bounds.left+bounds.width/2,bounds.top+bounds.height/2);
      test(viewer.dialog.open,'viewer image click stays open');
      const photo=viewer.stage.querySelector('img');
      checkCopyPath(photo,checkFile.path,'viewer copy local path');
      state.selectedPaths.add(find('movie.webm').path);
      await checkCopyFile(photo,checkFile.path,'viewer copies only clicked file');
      state.selectedPaths.delete(find('movie.webm').path);
      test(viewer.dialog.open,'copy file keeps viewer open');
      rightClick(photo);
      press('Escape');
      test(viewer.dialog.open && dom.contextMenu.classList.contains('hidden'),'viewer escape dismisses menu');
      const fit=Math.min(bounds.width,bounds.height);
      const picture=photo.getBoundingClientRect();
      test(Math.abs(picture.width-fit*0.72)<2 && Math.abs(picture.height-fit*0.72)<2,'viewer initial 72%');
      test(parseFloat(getComputedStyle(photo).borderRadius)>0,'viewer rounded image');
      const wheel=deltaY=>viewer.stage.dispatchEvent(new WheelEvent('wheel',{
        bubbles:true,cancelable:true,deltaY,clientX:bounds.left+bounds.width/2,clientY:bounds.top+bounds.height/2
      }));
      test(!wheel(-100) && photo.getBoundingClientRect().width>picture.width,'viewer wheel zoom in');
      wheel(100);
      test(Math.abs(photo.getBoundingClientRect().width-picture.width)<2,'viewer wheel zoom out');
      wheel(-5000);
      test(photo.classList.contains('can-pan') && Math.abs(photo.getBoundingClientRect().width-fit*8)<2
        && document.elementFromPoint(38,Math.floor(bounds.top+bounds.height/2)).closest('button')===viewer.prev,
        'viewer maximum zoom leaves arrows accessible');
      wheel(5000);
      test(Math.abs(photo.getBoundingClientRect().width-fit*0.2)<2,'viewer minimum zoom');
      clickAt(bounds.left+4,bounds.top+4);
      test(!viewer.dialog.open && !viewer.stage.childElementCount,'viewer click empty margin');
      checkCopyPath(card,checkFile.path,'gallery copy after viewer');
      await checkCopyFile(card,checkFile.path,'gallery copy file');
      doubleClick(card.querySelector('img'));
      test(viewer.zoom===0.72,'viewer reset on reopen');
      wheel(-400);
      const savedZoom=viewer.zoom;
      const nextVideo=state.media.find(item=>item.kind==='video');
      viewer.next.click();
      const fullVideo=viewer.stage.querySelector('video');
      await until(()=>fullVideo?.readyState>=1,'viewer video');
      test(fullVideo.src===nextVideo.url && fullVideo.controls && previewPlaybackTarget()===fullVideo,'viewer full video');
      test(wheel(-100) && !fullVideo.style.transform,'viewer zoom excludes video');
      press('ArrowLeft');
      await until(()=>viewer.stage.querySelector('img')?.classList.contains('can-pan'),'viewer pan after navigation');
      const returned=viewer.stage.querySelector('img').getBoundingClientRect();
      test(savedZoom>1 && viewer.zoom===savedZoom && Math.abs(returned.width-fit*savedZoom)<2
        && viewer.x===0 && viewer.y===0,'viewer keeps zoom through video and centers photo');
      test(fullVideo.paused && !fullVideo.hasAttribute('src') && viewer.name.textContent===checkFile.name,'viewer release video');
      const previousPhoto=viewer.stage.querySelector('img');
      const secondPhoto={kind:'image',name:'still.jpg',path:dir+'\\still.jpg',url:nextVideo.thumbnailUrl};
      viewer.items.splice(1,0,secondPhoto);
      let firstSize;
      const watchSwap=new MutationObserver(()=>{
        const img=viewer.stage.querySelector('img');
        firstSize ??= img?.complete && img.naturalWidth>0 ? img.getBoundingClientRect().width/img.offsetWidth : 0;
      });
      watchSwap.observe(viewer.stage,{childList:true});
      viewer.next.click();
      test(viewer.stage.firstElementChild===previousPhoto,'viewer keeps previous frame during decode');
      await until(()=>firstSize!==undefined,'viewer swaps decoded photo');
      checkCopyPath(viewer.stage.querySelector('img'),secondPhoto.path,'viewer copy after navigation');
      await checkCopyFile(viewer.stage.querySelector('img'),secondPhoto.path,'viewer copy file after navigation');
      watchSwap.disconnect();
      test(Math.abs(firstSize-savedZoom)<0.01,'viewer first frame already zoomed');
      viewer.prev.click();
      viewer.next.click();
      viewer.prev.click();
      await until(()=>!viewer.pendingImage && viewer.stage.querySelector('img')?.src===checkFile.url,'viewer fast navigation');
      viewer.items.splice(1,1);
      viewer.prev.click();
      test(viewer.name.textContent==='movie.webm','viewer wrap and skip documents');
      press('ArrowRight');
      press('Escape');
      await delay(50);
      test(!viewer.dialog.open && !viewer.stage.childElementCount && state.selected.path===checkFile.path,'viewer escape');
      doubleClick(dom.preview.querySelector('img'));
      viewer.next.click();
      document.querySelector('#viewer-close').click();
      test(!viewer.dialog.open && state.selected.path===nextVideo.path,'viewer close and selection');
      doubleClick(virtualCards.get(state.media.indexOf(nextVideo)));
      const enlarged=viewer.stage.querySelector('video');
      await until(()=>enlarged?.readyState>=1,'double click video card');
      enlarged.pause();
      enlarged.muted=true;
      window.dispatchEvent(new KeyboardEvent('keydown',{code:'Space',key:' '}));
      await until(()=>!enlarged.paused && dom.preview.querySelector('video').paused,'viewer space targets foreground');
      const stage=viewer.stage.getBoundingClientRect();
      const close=document.querySelector('#viewer-close').getBoundingClientRect();
      test(viewer.prev.getBoundingClientRect().right<=stage.left && viewer.next.getBoundingClientRect().left>=stage.right
        && close.left>=stage.right && close.bottom<=stage.top && stage.bottom<=innerHeight,'viewer control positions');
      enlarged.click();
      test(viewer.dialog.open,'viewer video click stays open');
      clickAt(10,10);
      test(enlarged.paused && !viewer.dialog.open,'viewer backdrop stops video');
      toggleMediaFilter('video');
      await until(()=>virtualCards.get(state.media.indexOf(checkFile))?.dataset.path===checkFile.path,'viewer filtered card');
      doubleClick(virtualCards.get(state.media.indexOf(checkFile)));
      test(viewer.dialog.open && !viewer.next.offsetWidth && !viewer.prev.offsetWidth,'viewer single filtered item');
      press('Escape');
      toggleMediaFilter('video');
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
