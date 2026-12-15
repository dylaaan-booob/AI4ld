"""Fixed response structures from Allfold 336f47f2 test_pdf_discovery and test_pdf_http."""


def cases(work):
    ieee = "/https/ieeexplore.ieee.org"
    get = ieee + "/stampPDF/getPDF.jsp?tp=&arnumber=123&ref="
    stamp = ieee + "/stamp/stamp.jsp?tp=&arnumber=123"
    article = "https://ieeexplore.ieee.org/document/123"
    oup = "/https/academic.oup.com"
    cite = oup + "/Citation/Download?resourceId=123&resourceType=3&citationFormat=2"
    optica = "/https/opg.optica.org"
    media = optica + "/viewmedia.cfm?uri=ol-1-2-3"
    sage = "/https/journals.sagepub.com/doi/pdf/10.1234/"
    cdn = "/https/cdn.example.org"

    def url(path):
        return "https://" + path[7:]

    def link(path):
        return {"URL":url(path), "content-type":"application/pdf"}

    def frame(path):
        return f'<iframe src="{url(path)}"></iframe>'.encode()

    ppr = "/https/europepmc.org/articles/PPR123?pdf=render"
    backup = cdn + "/backup.pdf"
    yield work("checkppr", "https://journals.sagepub.com/doi/10.1234/checkppr",
               link=[{**link(backup), "content-version":"am"}]), "API02", [
        (sage + "checkppr", url(ppr)), (ppr, None), (backup, None),
    ]

    # P2 must reject an explicit conflict even when the final PDF is opaque.
    start = cdn + "/entry"
    intermediate = "/https/europepmc.org/article/PPR/PPR123"
    archive = "/https/proceedings.mlr.press/v10/other/other.pdf"
    yield work("midway", link=[link(ppr), link(archive), link(start), link(backup)]), "API02", [
        (start, url(intermediate)), (intermediate, url(cdn + "/wrong.pdf")),
        (cdn + "/wrong.pdf", b"%PDF-wrong"), (backup, None),
    ]

    # A registered PDF can return HTML instead. Its version declaration
    # belongs to the named resource, not another link chosen from that HTML.
    yield work("reselect", link=[{**link(start), "content-version":"vor"}]), "API02", [
        (start, (f'<meta name="citation_doi" content="10.1234/reselect">'
                 f'<meta name="citation_pdf_url" content="{url(ppr)}">'
                 f'<meta name="citation_pdf_url" content="{url(archive)}">'
                 f'<meta name="citation_pdf_url" content="/new-file.pdf">').encode()),
        (cdn + "/new-file.pdf", None),
    ]

    nature = "/https/www.nature.com"
    entry, copy = nature + "/start", nature + "/author-copy.pdf"
    for key, versions in [("linked-copy", ["am"]), ("redirected-copy", ["am", "vor"])]:
        links = [{**link(entry), "content-version": "vor"}]
        links.extend({**link(copy), "content-version": v} for v in versions)
        page = (f'<meta name="citation_doi" content="10.1234/{key}">'
                '<article><a data-track-action="download pdf" href="/author-copy.pdf">Download PDF</a></article>')
        yield work(key, url(nature + "/landing"), link=links), "API02", [
            (entry, page.encode() if key == "linked-copy" else url(copy)), (copy, None),
        ]

    for key in ("sage-reader", "sage-redirect"):
        path = sage + key
        copy = path.replace("/pdf/", "/epdf/") if key == "sage-reader" else backup
        response = b'<a href="/doi/epdf/10.1234/sage-reader">PDF</a>' if key == "sage-reader" else url(copy)
        yield work(key, "https://journals.sagepub.com/article",
                   link=[{**link(copy), "content-version": "am"}]), "API02", [
            (path, response), (copy, None),
        ]

    for key, landing, wrong in [
        ("pii-conflict", "https://www.sciencedirect.com/science/article/pii/S014067362400123X",
         "/https/www.sciencedirect.com/science/article/pii/S014067362600123X/pdfft"),
        ("ieee-conflict", article, get.replace("arnumber=123", "arnumber=999")),
    ]:
        yield work(key, landing, link=[{**link(start), "content-version": "vor"}, link(backup)]), "API02", [
            (start, url(wrong)), (wrong, b"%PDF-wrong"), (backup, None),
        ]

    yield work("same-site","https://journals.sagepub.com/article"), "R005", [
        (sage + "same-site", b'<article><a href="/copy">Download PDF</a></article>'),
        ("/https/journals.sagepub.com/copy", None),
    ]

    for key, versions in [("accepted", ["am"]), ("uncertain", ["vor", "am"])]:
        path = sage + key
        links = [{**link(path), "content-version": version} for version in versions]
        yield work(key, "https://journals.sagepub.com/article", link=links), "API02", [(path, None)]

    # Allfold test_pdf_discovery.py 1800–1816 and 1888–1900.
    acs = "/https/pubs.acs.org"
    yield work("labels", link=[link(acs + "/start")]), "API02", [
        (acs + "/start", b"""<meta name="citation_doi" content="10.1234/labels">
         <meta name="citation_pdf_url" content="/supp"><meta name="citation_pdf_url" content="/material">
         <meta name="citation_pdf_url" content="/support"><meta name="citation_pdf_url" content="/file?role=dataset">
         <meta name="citation_pdf_url" content="/main"><article>
         <a href="/main"><span hidden>Supporting Information</span></a>
         <a href="/supp">Supporting
            Information<span aria-hidden="true">open in new tab</span></a>
         <a href="/material" aria-label="Supporting   Material">Read</a>
         <a href="/support" title="Supporting PDF">Read</a>
         <a class="article-pdfLink" href="/body">Article PDF<span style="display:none">Supplement</span></a>
         </article>"""),
        (acs + "/main", b"unavailable"),
        (acs + "/body", None),
    ]
    yield work("chain", link=[link(acs + "/article")]), "API02", [
        (acs + "/article", b"""<meta name="citation_doi" content="10.1234/chain">
         <article><a href="/data#role">Supporting Material</a>
         <a class="article-pdfLink" href="/next">Read</a></article>"""),
        (acs + "/next", b"""<meta name="citation_pdf_url" content="/data#page=2">
         <article><a href="/full">Article PDF</a></article>"""),
        (acs + "/full", None),
    ]
    yield work("roles", link=[link(acs + path) for path in ("/draft", "/other", "/correct")]), "API02", [
        (acs + "/draft", b"""<meta name="citation_doi" content="10.1234/roles">
         <meta name="dc.type" content="info:eu-repo/semantics/preprint">
         <meta name="citation_pdf_url" content="/file">"""),
        (acs + "/other", b"""<meta name="citation_doi" content="10.1234/roles">
         <article><a class="article-pdfLink" href="/conflict">Read</a></article>"""),
        (acs + "/conflict", b"""<meta name="citation_doi" content="10.1234/unrelated">
         <article><a href="/file">Article PDF</a></article>"""),
        (acs + "/correct", None),
    ]

    siam = "/https/epubs.siam.org/doi/"
    yield work("atypon","https://epubs.siam.org/doi/10.1234/atypon"), "R039", [
        (siam+"pdf/10.1234/atypon", b'<a href="/doi/epdf/10.1234/other">Read</a>'
         b'<a href="/doi/epdf/10.1234/atypon">Read</a>'),
        (siam+"epdf/10.1234/atypon", None),
    ]
    yield work("priority","https://example.org/article",link=[
        link(siam+"epdf/10.1234/priority"),link(cdn+"/direct")]),"API02",[(cdn+"/direct",None)]
    # A verification iframe must never be chosen. Within Stamp only the target is legal.
    yield work("stamp", article), "R025", [
        (get, b"<title>Verify you are human</title>" + frame(cdn + "/security")),
        (stamp, frame(stamp.replace("123","987")) + frame(cdn + "/supplement.pdf") + frame(stamp + "&ok")),
        (stamp + "&ok", b'<frameset><frame src="/file.pdf"></frameset>'),
        (ieee + "/file.pdf", None),
    ]
    yield work("access-progress", article), "R025", [
        (get, (None, "stage=first", frame(get))),
        (get, ("stage=first", "stage=second", frame(get))),
        (get, ("stage=second", None, None)),
    ]
    # A sequence of reader documents can be longer than a single HTTP chain.
    chain = [(get, frame(stamp))]
    for i in range(23):
        chain.append((stamp, f'<!-- {i} -->'.encode() + frame(stamp)))
    chain.append((stamp, None))
    yield work("long-reader", article), "R025", chain
    yield work("loop", article), "R025", [
        (get, (None, "stage=same", frame(get))), (get, ("stage=same", "stage=same", frame(get))), (stamp, None),
    ]
    yield work("validation", article), "R025", [
        (get, b'<iframe src="/_Incapsula_Resource?id=123">Request unsuccessful. Incapsula incident ID: 456</iframe>'),
        (stamp, b'<iframe src="/file.pdf"></iframe>'),
        (ieee + "/file.pdf", None),
    ]
    yield work("oxford","https://academic.oup.com/abc/article/1/2/3/123"), "R020", [
        (cite, b'% header\n@article{example, doi={10.1234/oxford},url={/article},eprint={/article-pdf/target}}'),
        (oup + "/article-pdf/target",None),
    ]
    yield work("optica","https://opg.optica.org/abstract.cfm?uri=ol-1-2-3",link=[link(media)]), "API02", [
        (media,b'<frameset><frame src="menu.html"><frame src="Files/Body.PDF?sig=Keep"></frameset>'),
        (optica + "/Files/Body.PDF?sig=Keep", None),
    ]
    hops = [sage + "redirects"] + [cdn + f"/hop/{i}" for i in range(20)]
    yield work("redirects","https://journals.sagepub.com/article"), "R005", [
        (start,url(end)) for start,end in zip(hops,hops[1:])] + [(hops[-1],None)]
    # The initial publisher registration cannot prove a new link from another site.
    yield work("intermediary","https://journals.sagepub.com/article"), "R005", [
        (sage + "intermediary", url(cdn + "/page")),
        (cdn + "/page", b'<meta name="citation_doi" content="10.1234/intermediary">'
         b'<meta name="fulltext_pdf_url" content="/later">'
         b'<meta name="citation_pdf_url" content="/attachment">'
         b'<meta name="citation_pdf_url" content="/current">'
         b'<article><a href="/attachment">Supplementary information</a></article>'),
        (cdn + "/current", None),
    ]


def reply(site):
    path = site.path
    seq = site.server.replies[path]
    if not seq:
        site.send_error(404)
        return
    data = seq.pop(0)
    cookie = None
    if isinstance(data, tuple):
        expected, cookie, data = data
        if expected and expected not in site.headers.get("Cookie", ""):
            site.send_error(403)
            return
    site.send_response(302 if isinstance(data,str) else 200)
    if cookie:
        site.send_header("Set-Cookie", cookie + "; Path=/; SameSite=Lax")
    site.send_header("Cache-Control", "no-store")
    if isinstance(data,str):
        site.send_header("Location", data)
    site.end_headers()
    if isinstance(data,bytes):
        site.wfile.write(data)
    if data is None:
        site.wfile.write(b"%PDF-reader")
