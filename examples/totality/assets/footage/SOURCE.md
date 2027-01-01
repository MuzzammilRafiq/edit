# Footage source

`eclipse.mp4` is an excerpt from [Total Solar Eclipse: Official NASA Broadcast, Mazatlán Location](https://images.nasa.gov/details/TIME%20WARP%20TOTAL%20SOLAR%20ECLIPSE%20TIMELAPSE_HD), a time-lapse filmed on April 8, 2024. Credit NASA / Mike Toillion.

NASA content is generally not subject to copyright in the United States. See [NASA's media guidelines](https://www.nasa.gov/nasa-brand-center/images-and-media/). NASA does not endorse this project.

The original soundtrack is not included because its rights are unclear. The excerpt was made from the original download with:

```sh
ffmpeg -ss 20 -t 56 -i original.mp4 -an -vf fps=30000/1001,scale=1280:-2 \
  -c:v libx264 -preset slow -crf 24 -pix_fmt yuv420p eclipse.mp4
```
