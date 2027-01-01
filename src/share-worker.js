// Hold the share only until its own window collects it. Never cache inbox data.
const pending=new Map()
self.addEventListener('fetch',event=>{
 const {request,resultingClientId:id}=event
 if(request.method!=='POST'||request.mode!=='navigate'||new URL(request.url).pathname!=='/share')return
 const data=request.formData()
 event.waitUntil(new Promise(resolve=>{
  const timeout=setTimeout(()=>{pending.delete(id);resolve()},30000)
  pending.set(id,client=>{
   clearTimeout(timeout)
   pending.delete(id)
   resolve(data.then(form=>{
    const files=form.getAll('files').filter(file=>file instanceof File&&file.name)
    const text=[...new Set(['title','text','url'].map(key=>form.get(key)).filter(Boolean))].join('\n')
    client.postMessage({files,text})
   }).catch(()=>client.postMessage(null)))
  })
 }))
 event.respondWith(fetch('/'))
})
self.addEventListener('message',event=>{
 if(event.data==='collect')pending.get(event.source.id)?.(event.source)
})
