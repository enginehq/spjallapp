"""Writes the feed that Sparkle reads, for publish-mac.sh.

    appcast.py FILE SITE ARCHIVE VERSION BUILD SIGNATURE NOTES

SIGNATURE is what Sparkle's sign_update prints.
"""

import email.utils
import re
import sys
from xml.sax.saxutils import escape, quoteattr

feed, site, archive, version, build, signature, notes = sys.argv[1:]
fields = dict(re.findall(r'(sparkle:edSignature|length)="([^"]+)"', signature))
with open(feed, "w", encoding="utf-8") as out:
    out.write(f"""<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>Spjallapp</title>
    <item>
      <title>Spjallapp {version}</title>
      <pubDate>{email.utils.formatdate(usegmt=True)}</pubDate>
      <sparkle:version>{build}</sparkle:version>
      <sparkle:shortVersionString>{version}</sparkle:shortVersionString>
      <sparkle:minimumSystemVersion>14.0</sparkle:minimumSystemVersion>
      <sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>
      <description sparkle:format="plain-text">{escape(notes)}</description>
      <enclosure url={quoteattr(f"{site}/mac/releases/{archive}")} type="application/octet-stream"
        sparkle:edSignature={quoteattr(fields["sparkle:edSignature"])} length={quoteattr(fields["length"])}/>
    </item>
  </channel>
</rss>
""")
