// Classic drpy declarative rule JS fixture using jsp.pdfa / jsp.pdfh / jsp.pd HTML selectors.
var rule = {
  title: "Drpy演示影院",
  host: "__DRPY_HOST__",
  url: "/list/fyclass/fypage",
  searchUrl: "/search?wd=**&pg=fypage",
  headers: {
    "User-Agent": "OmniBox-Drpy/1.0",
  },
  class_name: "电影&剧集",
  class_url: "movie&series",
  推荐: "div.vod-card;a.title&&Text;img&&src;span.badge&&Text;a.title&&href",
  一级: "div.vod-card;a.title&&Text;img&&src;span.badge&&Text;a.title&&href",
  二级: {
    title: "h1.vod-title&&Text",
    img: "img.poster&&src",
    content: "p.synopsis&&Text",
    tabs: "ul.source-tabs&&li",
    lists: "div.episode-group",
  },
  搜索: "*",
};
