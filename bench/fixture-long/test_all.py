from clamp import clamp
from lerp import lerp
from mean import mean
from median import median
from spread import spread
from normalize import normalize
from scale import scale
from wrap import wrap
from sign import sign
from snap import snap
from ratio import ratio
from blend import blend
assert clamp(5, 0, 3) == 3
assert mean([1, 3]) == 2
assert median([3, 1, 2]) == 2
print('ok')
