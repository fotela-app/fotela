# Known faces

The photographs the face helper has to get right before fotela uses a face
model (`src/faces.rs`): it must find the faces in each, and must find the two
photographs of one person more alike than any two different people.

All four are official NASA photographs, in the public domain in the United
States as works of the US federal government (17 U.S.C. § 105), and marked
"Public domain" on Wikimedia Commons, where they were downloaded on
2026-12-05. NASA asks that its insignia not be used to imply endorsement;
these pictures are used only as test data. None comes from a private
collection.

| File | Who | Taken | Source |
| --- | --- | --- | --- |
| `williams-2004.jpg` | Sunita Williams, NASA astronaut | 2004, official portrait | https://commons.wikimedia.org/wiki/File:Sunita_Williams.jpg (NASA, from jsc.nasa.gov) |
| `williams-2018.jpg` | Sunita Williams, NASA astronaut | 31 July 2018, by Robert Markowitz (NASA) | https://commons.wikimedia.org/wiki/File:Sunita_Williams_in_2018.jpg (NASA's Flickr, nasa2explore 43757130882) |
| `whitson-2001.jpg` | Peggy Whitson, NASA astronaut | 28 November 2001, official portrait (jsc2001-03044) | https://commons.wikimedia.org/wiki/File:Peggy_Whitson.jpg |
| `apollo11.jpg` | The Apollo 11 crew: Neil Armstrong, Michael Collins, Edwin Aldrin | 14 April 1969 | https://commons.wikimedia.org/wiki/File:Apollo_11_Crew.jpg (NASA Human Space Flight Gallery) |

Each was taken from the 960-pixel rendition Commons serves, scaled to 640
pixels on its long edge with Lanczos resampling (Pillow 13.0.0), and saved as
a baseline JPEG without metadata at the highest quality, from 90 down in steps
of 5, that keeps it under 100,000 bytes (90, 90, 85, 90 in the order above).

What the helper finds in them (fotela-faces, 2026-12-05) is in `KNOWN_FACES`
in `src/faces.rs`: one face in each portrait and three in the crew photo.
The two photographs of Sunita Williams, fourteen years apart, have a cosine of
0.625 with SFace and 0.685 with EdgeFace; no two different people in these
pictures go above 0.250 with SFace or 0.146 with EdgeFace.
