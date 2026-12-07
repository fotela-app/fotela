# What the face models are, pinned. Read by scripts/fetch-face-models.sh and
# scripts/convert-edgeface.sh. A checksum pins what is fetched or made; it
# does not vouch for it. Measured 2026-12-04 and 2026-12-05.

# OpenCV's model zoo: YuNet (MIT) and SFace (Apache-2.0), stored with git LFS.
OPENCV_ZOO_COMMIT=48b10fa505aeb51fbd127fc60a5c660040e823b7
OPENCV_ZOO_MEDIA=https://media.githubusercontent.com/media/opencv/opencv_zoo/$OPENCV_ZOO_COMMIT/models
YUNET_FILE=face_detection_yunet_2026may.onnx
YUNET_URL=$OPENCV_ZOO_MEDIA/face_detection_yunet/$YUNET_FILE
YUNET_SHA256=ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0
SFACE_FILE=face_recognition_sface_2021dec.onnx
SFACE_URL=$OPENCV_ZOO_MEDIA/face_recognition_sface/$SFACE_FILE
SFACE_SHA256=0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79

# EdgeFace-base (CC BY-NC-SA 4.0): the PyTorch checkpoint in the authors'
# repository, and the ONNX file scripts/convert-edgeface.sh makes from it.
EDGEFACE_REPO=https://github.com/otroshi/edgeface
EDGEFACE_COMMIT=ba955538e06a03249ce4f6a3217a1031b44b631f
EDGEFACE_CHECKPOINT_SHA256=95861c09b22810136f43ec98845e7f09bfc3c43f5a804984a7bd2eac20abc30c
EDGEFACE_FILE=edgeface_base.onnx
EDGEFACE_SHA256=cfb52d643b184ac8be7da59974be61e733114452df28b7c03cc7e3a3f354b724
# Where the maintainer publishes the converted file. Publishing it is the
# maintainer's step; until then this address answers 404.
EDGEFACE_URL=https://github.com/fotela-app/fotela/releases/download/face-models-1/$EDGEFACE_FILE
