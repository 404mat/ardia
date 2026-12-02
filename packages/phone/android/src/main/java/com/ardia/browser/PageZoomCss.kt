package com.ardia.browser

import org.json.JSONObject

internal object PageZoomCss {
    private const val STYLE_ID = "__ardia_page_zoom"

    fun script(host: String?, zoom: Double): String {
        val quotedHost = host?.let(JSONObject::quote) ?: "null"
        return "(function(){var h=$quotedHost,z=$zoom;if(h!==null&&location.hostname!==h)return;" +
            "var d=document.documentElement;if(!d)return;var s=document.getElementById('$STYLE_ID');" +
            "if(z===1){if(s)s.remove();return;}" +
            "if(!s){s=document.createElement('style');s.id='$STYLE_ID';d.appendChild(s);}" +
            "s.textContent='html{zoom:'+z+' !important}';})();"
    }
}
