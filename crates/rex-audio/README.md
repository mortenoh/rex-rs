# rex-audio

Sound output for [Rex](https://www.superlogical.com/rex) blocks. Open the default
output device, or another one by name, and push stereo samples to it. `waiting`
returns the number of samples still queued, which helps to keep sound and video in
sync.

With the feature `player`, the crate also plays music files. `Player` decodes them in a
thread of its own and continues with the next file without a gap. `Track` only decodes, and
`Resampler` changes the sample rate. `spectrum` tells how loud each pitch is.

Sound plays on the machine that runs the block, which may not be the one you are
sitting at.

The crate also includes `rex-beep`, a block that plays a test tone on each output
device so you can find the one you hear.
