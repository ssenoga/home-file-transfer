const demo = document.querySelector('#demo')
const flight = document.querySelector('#flight')
const parcel = document.querySelector('#parcel')
const statusText = document.querySelector('#status')
let delivered = false

demo.hidden = false
demo.addEventListener('click', () => {
  demo.disabled = true
  const length = flight.getTotalLength()
  const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches
  const start = performance.now()
  statusText.textContent = 'Simulating a photo transfer on this page…'

  function frame(now) {
    const progress = reduced ? 1 : Math.max(0, Math.min(1, (now - start) / 1200))
    if (progress < 1) {
      const point = flight.getPointAtLength(length * (delivered ? 1 - progress : progress))
      parcel.setAttribute('transform', `translate(${point.x} ${point.y - 32})`)
      parcel.setAttribute('visibility', 'visible')
      requestAnimationFrame(frame)
      return
    }
    delivered = !delivered
    document.querySelector('#direction').setAttribute('d', delivered ? 'M222 313l-10 24 26-3' : 'm498 331 19 18-26 4')
    parcel.setAttribute('visibility', 'hidden')
    document.querySelector('#phone').setAttribute('visibility', delivered ? 'hidden' : 'visible')
    document.querySelector('#received').setAttribute('visibility', delivered ? 'visible' : 'hidden')
    document.querySelector('#laptop').setAttribute('visibility', delivered ? 'hidden' : 'visible')
    demo.querySelector('span').textContent = delivered ? 'Send it back' : 'Try the demo'
    statusText.textContent = delivered ? 'Demo complete. The sample photo is on the phone.' : 'Demo complete. The sample photo is back on the laptop.'
    demo.disabled = false
  }
  requestAnimationFrame(frame)
})
