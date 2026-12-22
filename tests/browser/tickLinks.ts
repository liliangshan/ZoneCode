import {expect,type FrameLocator,type Locator,type TestInfo} from '@playwright/test';

export const address='https://docs.invalid/a_(b)?a=1&b=2';
const inside='https://inside.invalid/hidden';
const web='www.example.invalid/next';
const file='docs/notes.md#L2-L4';
const slashes=(n:number)=>'\\'.repeat(n);
const mark='`';
const pair=mark+'sample '+inside+mark;
const right=['】','）','”','」','』','》'];

// Each row is checked against its own literal text, not just aggregate anchor counts.
export const userRows=[
  ...[0,1,2,3,4,31,32].map(n=>`${address} · ${slashes(n)}${mark} plain **text** ${web} end`),
  `${address} · ${pair} · ${web} end`,
  `${address} · ${mark}${inside}${mark} ${web} end`,
  `${address} · ${pair} · ${mark} tail ${web} end`,
  `${address} · ${mark} tail [Guide](${inside}) ${web} end`,
  `${address} · ${mark} tail ![Guide](${inside}) ${web} end`,
  `${address} · ${mark} tail \\![Guide](${inside}) ${web} end`,
  `${address} · ${mark} tail [Guide](notes:bad ${inside} [file](${file})) ${web} end`,
  `${address} · ${mark} tail ${web} end`,
];
export const literalRows=[
  ...[0,1,2,3,4,31,32].flatMap(n=>{
    const prefix=`孤立 ${slashes(n)}${mark} · ${slashes(n)}![item](`;
    return [prefix+inside,prefix+inside+')',prefix+inside+' "open ) '+inside,prefix+'../bad '+inside+' [nested]('+file+'))'];
  }),
  ...['[item](','![item](','\\![item]('].flatMap(start=>[
    start+mark+' '+inside,
    start+'bad '+mark+')'+mark+' '+inside+' [nested]('+file+')',
    start+'notes: '+inside+' '+mark+' '+inside+')',
    start+inside+' "a ) '+inside+'")',
    start+'bad '+mark+')'+mark+' '+inside+' [nested]('+file+'))',
  ]),
  'tick ` file:///outside //www.example.invalid/no src/www.example.invalid/no ftp://www.example.invalid/no',
  'tick ` www.example.invalid\\file '+ 'https://name@docs.invalid/path',
  'tick ` [web](https://docs.invalid/a b) [notes](../notes.md) [bad](file:///outside)',
  'tick ` [web](notes: [next]('+inside+') "nested ) '+inside+'")',
  ...right.flatMap(c=>[
    `tick ${mark} [rejected](notes:xx${c}${inside} [nested](${file}))`,
    `tick ${mark} ![image](https://images.invalid/cover "caption${c}${inside}")`,
    `tick ${mark} \\![open](https://images.invalid/cover "caption )${c}${inside}`,
    `literal ${mark}text ${c}${inside} [nested](${file})${mark}`,
  ]),
  'a [tick ` in label](https://inside.invalid/hidden)',
  'a ![tick ` in label](https://inside.invalid/hidden',
  'a [file](../x ` https://inside.invalid/hidden)',
  'a ` ![x](notes:xx \\) https://inside.invalid/hidden)',
];

export async function userReport(root:Locator,rows:string[],targets:string[][],phase:string){
  const report=await root.evaluate((el,{rows,targets})=>{
    const lines:{text:string; anchors:HTMLAnchorElement[]}[]=[{text:'',anchors:[]}];
    for(const node of el.childNodes){
      const current=lines.at(-1)!;
      if(node.nodeName==='BR'){lines.push({text:'',anchors:[]});continue;}
      current.text+=node.textContent;
      if(node.nodeName==='A')current.anchors.push(node as HTMLAnchorElement);
    }
    const bad:number[]=[];
    for(const [i,line] of lines.entries()){
      const wanted=targets[i]!;
      if(line.anchors.length!==wanted.length || line.anchors.some((a,k)=>{
        const target=wanted[k]!;
        return !target || a.textContent!==target || a.href!==new URL(target.startsWith('www.')?'https://'+target:target).href ||
          a.target!=='_blank' || a.rel!=='noopener noreferrer' || !!a.childElementCount;
      }))bad.push(i);
    }
    return {rows:lines.length,literal:lines.every((line,i)=>line.text===rows[i]),bad,
      anchors:el.querySelectorAll('a').length,unexpected:el.querySelectorAll('img,button,[role=link],code,strong,em,del,[data-copy]').length};
  },{rows,targets});
  console.log('Z68:'+JSON.stringify({phase,...report}));
  expect.soft(report,phase).toEqual({rows:rows.length,literal:true,bad:[],anchors:targets.flat().length,unexpected:0});
  return report;
}
export const expectedUser=userRows.map(()=>[address,web]);

export async function scanReport(frame:FrameLocator){
  const stats=await frame.locator('html').evaluate(el=>{
    const scan=Reflect.get(el.ownerDocument.defaultView!,'llsScanMarkdownLinks');
    const pre='🌐 ` orphan ',url='https://docs.invalid/a_(b)',label='[x\\]y]('+url+')';
    const mismatches:number[]=[];
    for(const n of [0,1,2,3,4,511,512]){
      const prefix=pre+'\\'.repeat(n)+'!',start=prefix.length-Number(n%2===0);
      const open=new Set<number>(),spans=new Map<number,number>();
      const partial=scan(prefix+label.slice(0,-1),open,spans,false);
      const done=scan(prefix+label,undefined,spans,false);
      if(partial.length || open.size!==1 || !open.has(start) || done.length!==1 || done[0].start!==start ||
          done[0].end!==prefix.length+label.length || done[0].image!==(n%2===0) || done[0].label!=='x]y' || done[0].href!==url)mismatches.push(n);
    }
    const row=pre+label+' ![partial]('+url+'\r\n';
    const open=new Set<number>();
    const links=scan(row.repeat(2048),open,new Map(),false);
    const positions=links.every((link:any,i:number)=>link.start===i*row.length+pre.length &&
      link.end===link.start+label.length && open.has(link.end+1));
    const markdownOpen=new Set<number>();
    const regular=scan(row.repeat(8),markdownOpen,new Map());
    const spans=new Map<number,number>();
    scan('🌐 `pair` ` lone',new Set(),spans,false);
    return {mismatches,positions,links:links.length,open:open.size,markdown:regular.length+markdownOpen.size,closed:spans.get(3)===9};
  });
  console.log('Z68:'+JSON.stringify({phase:'scan',...stats}));
  expect(stats).toEqual({mismatches:[],positions:true,links:2048,open:2048,markdown:0,closed:true});
}

export const punctuationRows=right.flatMap(c=>['',' '].map(gap=>`案内${c}${gap}${address}。次${c}${gap}${web}。`));
export const expectedMarks=punctuationRows.map(()=>[address,web]);
// Preserve the explicitly supported nonempty single span and the historical
// empty-pair / open-code behavior. A backslash is not a Markdown escape here.
export const markdownCases=[
  `literal ${mark}open ${inside} [file](${file})`,
  `empty ${mark}${mark} ${inside} [file](${file})`,
  `double ${mark}${mark}sample ${inside}${mark}${mark} ${web} [file](${file})`,
  ...[1,2,3,4].map(n=>`escaped ${slashes(n)}${mark} ${inside} [file](${file})`),
  'pair '+pair+' [Guide]('+address+') [Notes]('+file+')',
  'escaped \\'+pair+' [Guide]('+address+') [Notes]('+file+')',
  `protected [outer](notes:bad ${mark})${mark} X】${inside} [nested](${file}))`,
  `protected ![outer](notes:bad X】${inside} [nested](${file})`,
  `protected [outer](../file "X】${inside} )`,
  'protected ftp://www.files.invalid/ //www.docs.invalid/x src/www.docs.invalid/ [x](../docs/note.md) [x](docs/note.md#L9-L1)',
];
export async function markdownReport(root:Locator,phase:string){
  const rows=root.locator('p');await expect(rows).toHaveCount(markdownCases.length+punctuationRows.length);
  const data=await rows.evaluateAll((nodes,{markdownCases,punctuationRows,address,web,inside})=>{
    const bad:number[]=[],counts:number[]=[];
    for(const [i,row]of nodes.entries()){
      const a=[...row.querySelectorAll('a')];counts.push(a.length);
      if(i===7||i===8){
        const expected=(i===7?'pair ':'escaped \\')+'sample '+inside+' Guide Notes';
        if(row.textContent!==expected || a.length!==2 || a[0]?.textContent!=='Guide' || a[0]?.getAttribute('href')!==address ||
          a[1]?.textContent!=='Notes'||a[1]?.getAttribute('role')!=='link'||a[1].hasAttribute('href') ||
          row.querySelector('code[data-copy]')?.textContent!=='sample '+inside || row.querySelector('code a'))bad.push(i);
      }else if(i<markdownCases.length){
        if(row.textContent!==markdownCases[i] || row.querySelector('a,img,button,code,[role=link],[data-copy]'))bad.push(i);
      }else if(row.textContent!==punctuationRows[i-markdownCases.length] || a.length!==2 || a[0]?.textContent!==address ||
          a[0]?.getAttribute('href')!==address || a[1]?.textContent!==web || a[1]?.getAttribute('href')!=='https://'+web)bad.push(i);
    }
    return {bad,code:counts.slice(0,9),protected:counts.slice(9,markdownCases.length),punctuation:counts.slice(markdownCases.length)};
  },{markdownCases,punctuationRows,address,web,inside});
  console.log('Z68:'+JSON.stringify({phase,...data}));
  expect.soft(data.bad,phase).toEqual([]);
  for(const i of [0,1,2,3,9,10,11,12])await rows.nth(i).click();
}

export async function longLine(frame:FrameLocator,examples=false){
  const results=await frame.locator('html').evaluate((el,examples)=>{
    const win=el.ownerDocument.defaultView!,scan=Reflect.get(win,'llsScanMarkdownLinks');
    const emit=Reflect.get(win,'emitSample');
    const piece=examples?'`[a](docs/a.md` `x` text "quote ![x](a) ':'🌐 `x` [x](docs/a.md) ';
    const end='` lone \\![x](https://inside.invalid/x) www.example.invalid/end';
    return [1024,4096,16384].map(n=>{
      const line=piece.repeat(n)+end,spans=new Map(),open=new Set();
      // Count actual scanner work on the original string. A wall clock is a
      // diagnostic only; a different machine need not meet a timing ratio.
      let visits=0,spanSteps=0;
      const counted=new Proxy(new String(line),{get(target,key){
        if(typeof key==='string'&&/^\d+$/.test(key))visits++;
        const v=Reflect.get(target,key,target);return typeof v==='function'?v.bind(target):v;
      }});
      const original=RegExp.prototype.test, exec=RegExp.prototype.exec;
      RegExp.prototype.test=function(s){if(this.sticky && s===counted as any)spanSteps++;return original.call(this,s);};
      RegExp.prototype.exec=function(s){if(this.sticky && s===counted as any)spanSteps++;return exec.call(this,s);};
      let links:any[];
      try {
        links=scan(counted,open,spans,false,examples?(path:string)=>path==='docs/a.md':undefined);
      } finally {
        RegExp.prototype.test=original;RegExp.prototype.exec=exec;
      }
      const start=performance.now();
      emit({type:'message/append',message:{id:'long-'+n,role:'user',text:line,segments:[]}});
      const row=win.document.querySelector(`[data-id=long-${n}] .userMessage_07S1Yg`)!;
      return {n,units:line.length,visits,spanSteps,scanned:links.length,open:open.size,literal:row.textContent===line,
        anchors:row.querySelectorAll('a').length,exact:row.querySelector('a')?.textContent==='www.example.invalid/end',
        ms:Math.round(performance.now()-start)};
    });
  },examples);
  console.log((examples?'Z70:':'Z68:')+JSON.stringify({phase:'long',results}));
  for(const r of results){
    expect.soft(r).toMatchObject({scanned:r.n+1,open:0,literal:true,anchors:1,exact:true});
    expect(r.visits).toBeGreaterThan(r.units);expect(r.visits).toBeLessThan(6*r.units);
    expect(r.spanSteps).toBeLessThanOrEqual(3*r.n+3);
  }
}

export const long=address+'&part='+'segment-'.repeat(12);
export const layoutUser=['A · '+address,'B · ` plain '+address,'C · ` ![blocked]('+inside,'D】'+long].join('\n');
const text=['A · [Guide]('+long+')','B · `sample` [Guide]('+long+')','C · ![blocked]('+inside,'D】'+long].join('\n');
export const layoutSegments=[{id:'body',kind:'text',text:text+'\n\n```ts\n'+'long_code '.repeat(52)+'\n```'},
  {id:'tool',kind:'tool',tool:{name:'Read',status:'success',input:{file_path:'sample'},resultText:text}}];

// Keep one checkpoint per attempt. The JSON reporter serializes it even on
// timeout; the verifier accepts only fixed stage names and layout coordinates.
export function layoutStage(info:TestInfo, stage:string, width?:number, theme?:string, region?:string, link?:string) {
  if (info.errors.length) return; // keep the first soft failure
  const description=[stage,width,theme,region,link].filter(v=>v!==undefined).join(':');
  const current=info.annotations.find(a=>a.type==='chat-layout');
  if (current) current.description=description;
  else info.annotations.push({type:'chat-layout',description});
}

export async function tickLayout(frame:FrameLocator,language:string,info:TestInfo,
  resize:(width:number,theme:'light'|'dark')=>Promise<void>, examples=false){
  const input=frame.locator('[data-role=composer]'),user=frame.locator('[data-role=user] .userMessage_07S1Yg');
  const assistant=frame.locator('[data-id=sample]'),body=assistant.locator('[data-segment-id=body]');
  const tool=assistant.locator('.toolResultMarkdown_ZUQaOA'),toggle=assistant.locator('.toolSummary_ZUQaOA');
  layoutStage(info,'language');
  await expect(frame.locator('html')).toHaveAttribute('lang',language);
  layoutStage(info,'expand');
  await toggle.hover();await toggle.press('Space');await expect(toggle).toHaveAttribute('aria-expanded','true');
  layoutStage(info,'input');
  await input.fill('draft\nsecond line');await input.evaluate((el:HTMLTextAreaElement)=>el.setSelectionRange(1,9,'backward'));
  const misses:string[]=[];
  let firstMiss:()=>void=()=>{};
  for(const width of [320,760])for(const theme of ['light','dark'] as const){
    const mark=(stage:string,region?:string,link?:string)=>layoutStage(info,stage,width,theme,region,link);
    mark('resize');await resize(width,theme);
    mark('theme');await expect(frame.locator('html')).toHaveAttribute('data-theme',theme);
    mark('width');await expect.poll(()=>frame.locator('[data-chat-view]').evaluate(el=>el.clientWidth)).toBe(width);
    mark('reflow');
    await assistant.evaluate(el=>new Promise<void>(done=>{const w=el.ownerDocument.defaultView!;w.requestAnimationFrame(()=>w.requestAnimationFrame(()=>done()));}));
    for(const [name,root]of [['user',user],['body',body],['tool',tool]] as const){
      const anchors=root.locator('a[href]');
      const style=async (a:Locator,link:string)=>{
        mark('focus',name,link);await a.focus();
        mark('hover',name,link);await a.hover();
        mark('focused',name,link);await expect(a).toBeFocused();
        mark('underline',name,link);await expect(a).toHaveCSS('text-decoration-line','underline');
        mark('style',name,link);
        return a.evaluate(el=>{
          const s=getComputedStyle(el);return [el.matches(':hover:focus'),s.fontSize,s.lineHeight,s.color,s.padding,s.borderWidth,s.outlineStyle];
        });
      };
      const reference=await style(anchors.first(),'reference');
      mark('count',name);const count=await anchors.count();
      if(count===3){
        const targets=examples?[anchors.nth(1),anchors.last()]:[anchors.nth(1)];
        for(const [i,target] of targets.entries()) {
          const link=i===0?'target':'long';
          const actual=await style(target,link);
          mark('compare',name,link);expect(actual).toEqual(reference);
          mark('accessible',name,link);await expect(target).toHaveAccessibleName((await target.textContent())!);
        }
        mark('compare',name,'reference');expect(reference[0]).toBe(true);
      } else {
        if(!misses.length)firstMiss=()=>mark('count',name);
        misses.push(`${name}/${width}/${theme}`);
      }
      mark('geometry',name);
      const m=await root.evaluate((el,{long,address,name})=>{
        const doc=el.ownerDocument,css=getComputedStyle(el),p=Array.from(el.querySelectorAll('p'));
        const a=Array.from(el.querySelectorAll('a')),pre=el.querySelector('pre');
        const overflow=Math.max(...[doc.documentElement,doc.querySelector('[data-chat-view]')!,el.closest('[data-role=messages]')!,el.closest('[data-id]')!,el,...p].map(n=>n.scrollWidth-n.clientWidth));
        if(pre)pre.scrollLeft=32;
        return {overflow,local:!pre || pre.scrollLeft>0 && getComputedStyle(pre).overflowX==='auto',
          align:p.every(n=>Math.abs(n.getBoundingClientRect().left-p[0]!.getBoundingClientRect().left)<=1),
          pad:css.padding,border:css.borderWidth,margin:p.length?getComputedStyle(p[0]!).marginBottom:css.marginBottom,
          correct:a.length===3 && a.every((n,i)=>n.textContent===(i===2?long:name==='user'?address:'Guide') && n.getAttribute('href')===(i<2&&name==='user'?address:long)),
          hidden:a.some(n=>n.hostname==='inside.invalid'),height:Math.round(el.getBoundingClientRect().height)};
      },{long,address,name});
      console.log((examples?'Z70:':'Z68:')+JSON.stringify({phase:'layout',language,name,width,theme,reference,count,...m}));
      expect(m.overflow).toBeLessThanOrEqual(1);expect(m).toMatchObject({local:true,align:true,hidden:false});
      if(!m.correct && count===3){
        if(!misses.length)firstMiss=()=>mark('destination',name);
        misses.push(`${name}/destination`);
      }
      if(language==='ja' && (width===320?theme==='light':theme==='dark')){
        mark('screenshot',name);
        await root.screenshot({path:info.outputPath(`${name}-${width}.png`),animations:'disabled'});
      }
    }
  }
  layoutStage(info,'collapse');
  await toggle.press('Enter');await expect(toggle).toHaveAttribute('aria-expanded','false');await expect(toggle).toBeFocused();
  layoutStage(info,'selection');
  expect(await input.evaluate((el:HTMLTextAreaElement)=>el.value==='draft\nsecond line'&&el.selectionStart===1&&el.selectionEnd===9&&el.selectionDirection==='backward')).toBe(true);
  firstMiss();
  expect.soft(misses).toEqual([]);
}
