package com.ardia.browser

import org.json.JSONObject

internal object PageZoomCss {
    private const val SHEET_KEY = "__ardiaPageZoomSheet"

    fun level(zoom: Double): Double = if (zoom.isFinite() && zoom > 0) PageZoom.clamp(zoom) else 1.0

    fun site(host: String?): String? = host?.lowercase()?.trim('.', ' ')?.removePrefix("www.")?.ifEmpty { null }

    fun script(host: String?, zoom: Double): String {
        val quotedSite = site(host)?.let(JSONObject::quote) ?: "null"
        val level = level(zoom)
        return "(function(){var s=$quotedSite,z=$level;" +
            "var h=String(location.hostname).toLowerCase().replace(/\\.+$/,'').replace(/^www\\./,'');" +
            "if(s!==null&&h!==s)return;" +
            "var d=document,k='$SHEET_KEY',sheet=d[k];" +
            "try{if(!sheet){if(z===1)return;sheet=new CSSStyleSheet();Object.defineProperty(d,k,{value:sheet});}" +
            "sheet.replaceSync(z===1?'':'html{zoom:'+z+' !important}');" +
            "if(z!==1&&Array.prototype.indexOf.call(d.adoptedStyleSheets,sheet)<0)d.adoptedStyleSheets=[...d.adoptedStyleSheets,sheet];" +
            "}catch(e){}})();"
    }
}
