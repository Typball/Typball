#include "wx/wxprec.h"

#ifndef WX_PRECOMP
#include "wx/wx.h"
#endif

#include "../include/wxdragon.h"
#include "wxd_utils.h"

#if wxdUSE_WEBVIEW

#include "wx/webview.h"
#include "wx/mstream.h"
#include "wx/filesys.h"
// Typball patch: wxd_WebView_PrintToPdf
#include "wx/cmndata.h"
#include <memory>
// Typball patch: wxd_WebView_ReserveScheme
#include <map>
#include <utility>
#include <vector>
// Typball patch: wxd_WebView_RunScriptAsync and WxdMacWebView on macOS
#ifdef __WXOSX__
#include "wx/osx/webview_webkit.h"
#include <CoreFoundation/CoreFoundation.h>
#include <objc/message.h>
#include <objc/runtime.h>
#endif

// Custom scheme handler that bridges wxWebViewHandler::GetFile to a Rust callback.
// We override GetFile rather than StartRequest because the base StartRequest
// already wraps the returned wxFSFile in a response and finishes it correctly.
class WxdRustWebViewHandler : public wxWebViewHandler
{
public:
    WxdRustWebViewHandler(const wxString& scheme,
                          wxd_WebViewHandler_Callback callback,
                          wxd_WebViewHandler_FreeData free_data,
                          wxd_WebViewHandler_DropUserdata drop_userdata,
                          void* userdata)
        : wxWebViewHandler(scheme), m_callback(callback), m_freeData(free_data),
          m_dropUserdata(drop_userdata), m_userdata(userdata)
    {
    }

    ~WxdRustWebViewHandler() override
    {
        if (m_dropUserdata)
            m_dropUserdata(m_userdata);
    }

    wxFSFile* GetFile(const wxString& uri) override
    {
        if (!m_callback)
            return nullptr;

        unsigned char* data = nullptr;
        size_t len = 0;
        char* mime = nullptr;
        if (!m_callback(uri.utf8_str(), m_userdata, &data, &len, &mime))
            return nullptr;

        // Copy the Rust-owned bytes into a stream that owns its buffer, then
        // hand the Rust bytes back so Rust frees what Rust allocated.
        wxMemoryOutputStream out;
        if (data && len > 0)
            out.Write(data, len);
        wxMemoryInputStream* stream = new wxMemoryInputStream(out);

        wxString mimeStr = mime ? wxString::FromUTF8(mime) : wxString();

        if (m_freeData)
            m_freeData(data, len, mime);

        return new wxFSFile(stream, uri, mimeStr, wxString()
#if wxUSE_DATETIME
                            , wxDateTime::Now()
#endif
        );
    }

private:
    wxd_WebViewHandler_Callback m_callback;
    wxd_WebViewHandler_FreeData m_freeData;
    wxd_WebViewHandler_DropUserdata m_dropUserdata;
    void* m_userdata;
};

// Typball patch: see wxd_webview.h (wxd_WebView_ReserveScheme)
#ifdef __WXOSX__
namespace {

class WxdDeferredWebViewHandler;

std::vector<wxString>&
WxdReservedSchemes()
{
    static std::vector<wxString> schemes;
    return schemes;
}

std::map<std::pair<wxWebView*, wxString>, WxdDeferredWebViewHandler*>&
WxdDeferredHandlers()
{
    static std::map<std::pair<wxWebView*, wxString>, WxdDeferredWebViewHandler*> handlers;
    return handlers;
}

// Registered before wxWebView::Create() in place of the real handler, which is only known
// afterwards. The web view owns it, so it goes away (and forgets itself) with the web view.
class WxdDeferredWebViewHandler : public wxWebViewHandler
{
public:
    WxdDeferredWebViewHandler(const wxString& scheme, wxWebView* webview)
        : wxWebViewHandler(scheme), m_webview(webview)
    {
        WxdDeferredHandlers()[std::make_pair(webview, scheme)] = this;
    }

    ~WxdDeferredWebViewHandler() override
    {
        WxdDeferredHandlers().erase(std::make_pair(m_webview, GetName()));
    }

    void SetTarget(wxSharedPtr<wxWebViewHandler> target) { m_target = target; }

    wxFSFile* GetFile(const wxString& uri) override
    {
        return m_target ? m_target->GetFile(uri) : nullptr;
    }

private:
    wxWebView* m_webview;
    wxSharedPtr<wxWebViewHandler> m_target;
};

// Typball patch: the web view wxd_WebView_Create makes on macOS. wx sends Cmd+C / Cmd+X pressed
// in the web view to wxWebView::Copy() / Cut(), which run `document.execCommand(...)` through
// eval(). A page whose Content-Security-Policy has no 'unsafe-eval' refuses that, and wx shows
// "Error running JavaScript: EvalError ..." instead of copying. Do what wxWebViewWebKit::Paste()
// already does: send the standard action to the WKWebView.
class WxdMacWebView : public wxWebViewWebKit
{
public:
    explicit WxdMacWebView(const wxWebViewConfiguration& config) : wxWebViewWebKit(config) {}

    void Copy() override { SendAction("copy:"); }
    void Cut() override { SendAction("cut:"); }

private:
    void SendAction(const char* action)
    {
        void* native = GetNativeBackend();
        Class appClass = objc_getClass("NSApplication");
        if (!native || !appClass)
            return;
        typedef id (*SharedApplication)(Class, SEL);
        id app = ((SharedApplication)objc_msgSend)(appClass, sel_registerName("sharedApplication"));
        if (!app)
            return;
        // [NSApp sendAction:action to:nil from:webView]: goes to the first responder
        typedef BOOL (*SendActionToFrom)(id, SEL, SEL, id, id);
        ((SendActionToFrom)objc_msgSend)(app, sel_registerName("sendAction:to:from:"),
                                         sel_registerName(action), nullptr, (id)native);
    }
};

} // namespace
#endif // __WXOSX__

extern "C" {

// Typball patch: see wxd_webview.h
WXD_EXPORTED void
wxd_WebView_ReserveScheme(const char* scheme)
{
#ifdef __WXOSX__
    if (!scheme || !scheme[0])
        return;
    const wxString name = wxString::FromUTF8(scheme);
    for (const wxString& known : WxdReservedSchemes())
    {
        if (known == name)
            return;
    }
    WxdReservedSchemes().push_back(name);
#else
    wxUnusedVar(scheme);
#endif
}

WXD_EXPORTED wxd_WebView_t*
wxd_WebView_Create(wxd_Window_t* parent, wxd_Id id, const char* url, wxd_Point pos, wxd_Size size,
                   long style, const char* name, const char* backend)
{
    wxWindow* parentWin = (wxWindow*)parent;
    wxString urlStr = url ? wxString::FromUTF8(url) : wxString();
    wxString nameStr = name ? wxString::FromUTF8(name) : wxWebViewNameStr;
    // Use wxWebViewBackendDefault if backend is null or empty string
    // On Windows, wxWebViewBackendDefault is "" which triggers Edge/IE auto-selection
    // On macOS/Linux, wxWebViewBackendDefault is "wxWebViewWebKit"
    wxString backendStr = (!backend || backend[0] == '\0') ? wxWebViewBackendDefault : wxString::FromUTF8(backend);

#ifdef __WXOSX__
    // Typball patch: create the WebKit view in two steps, as a WxdMacWebView (see above).
    // WKWebView takes its scheme handlers at creation only, so the reserved schemes get a
    // placeholder handler between the two steps.
    if (backendStr == wxWebViewBackendWebKit)
    {
        wxWebView* deferred = new WxdMacWebView(wxWebView::NewConfiguration(backendStr));
        for (const wxString& scheme : WxdReservedSchemes())
        {
            deferred->RegisterHandler(
                wxSharedPtr<wxWebViewHandler>(new WxdDeferredWebViewHandler(scheme, deferred)));
        }
        if (!deferred->Create(parentWin, id, urlStr, wxd_cpp_utils::to_wx(pos),
                              wxd_cpp_utils::to_wx(size), style, nameStr))
        {
            delete deferred;
            return nullptr;
        }
        return (wxd_WebView_t*)deferred;
    }
#endif

    wxWebView* webview = wxWebView::New(parentWin, id, urlStr, wxd_cpp_utils::to_wx(pos),
                                        wxd_cpp_utils::to_wx(size), backendStr, style,
                                        nameStr);

    return (wxd_WebView_t*)webview;
}

WXD_EXPORTED void
wxd_WebView_LoadURL(wxd_WebView_t* self, const char* url)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview && url) {
        webview->LoadURL(wxString::FromUTF8(url));
    }
}

WXD_EXPORTED void
wxd_WebView_Reload(wxd_WebView_t* self, int flags)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview) {
        webview->Reload((wxWebViewReloadFlags)flags);
    }
}

WXD_EXPORTED void
wxd_WebView_Stop(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview) {
        webview->Stop();
    }
}

WXD_EXPORTED bool
wxd_WebView_CanGoBack(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->CanGoBack() : false;
}

WXD_EXPORTED bool
wxd_WebView_CanGoForward(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->CanGoForward() : false;
}

WXD_EXPORTED void
wxd_WebView_GoBack(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview) {
        webview->GoBack();
    }
}

WXD_EXPORTED void
wxd_WebView_GoForward(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview) {
        webview->GoForward();
    }
}

WXD_EXPORTED void
wxd_WebView_ClearHistory(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview) {
        webview->ClearHistory();
    }
}

WXD_EXPORTED bool
wxd_WebView_IsBusy(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->IsBusy() : false;
}

WXD_EXPORTED int
wxd_WebView_GetCurrentURL(wxd_WebView_t* self, char* buffer, int len)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return 0;
    return wxd_cpp_utils::copy_wxstring_to_buffer(webview->GetCurrentURL(), buffer, len);
}

WXD_EXPORTED int
wxd_WebView_GetCurrentTitle(wxd_WebView_t* self, char* buffer, int len)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return 0;
    return wxd_cpp_utils::copy_wxstring_to_buffer(webview->GetCurrentTitle(), buffer, len);
}

WXD_EXPORTED int
wxd_WebView_GetPageSource(wxd_WebView_t* self, char* buffer, int len)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return 0;
    return wxd_cpp_utils::copy_wxstring_to_buffer(webview->GetPageSource(), buffer, len);
}

WXD_EXPORTED int
wxd_WebView_GetPageText(wxd_WebView_t* self, char* buffer, int len)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return 0;
    return wxd_cpp_utils::copy_wxstring_to_buffer(webview->GetPageText(), buffer, len);
}

WXD_EXPORTED bool
wxd_WebView_CanSetZoomType(wxd_WebView_t* self, int type)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->CanSetZoomType((wxWebViewZoomType)type) : false;
}

WXD_EXPORTED int
wxd_WebView_GetZoom(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return 0;

#ifdef __WXMSW__
    // On Windows with IE backend, GetZoom() internally calls GetZoomFactor()
    // which can trigger an assertion failure with the optical zoom API.
    // Detect IE backend and return a safe default instead of crashing.
    wxString backendName = webview->GetClassInfo()->GetClassName();
    if (backendName.Contains("IE")) {
        // IE backend - GetZoom is unreliable, return medium as default
        // The zoom type should have been set to Layout at creation time
        // to make SetZoom work, but GetZoom may still fail
        return (int)wxWEBVIEW_ZOOM_MEDIUM;
    }
#endif

    return (int)webview->GetZoom();
}

WXD_EXPORTED int
wxd_WebView_GetZoomType(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? (int)webview->GetZoomType() : 0;
}

WXD_EXPORTED void
wxd_WebView_SetZoom(wxd_WebView_t* self, int zoom)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return;

#ifdef __WXMSW__
    // On Windows with IE backend, SetZoom internally calls SetIEOpticalZoomFactor
    // which can trigger assertion failures. Skip zoom operations on IE backend
    // as they are unreliable.
    wxString backendName = webview->GetClassInfo()->GetClassName();
    if (backendName.Contains("IE")) {
        // IE backend - SetZoom is unreliable, skip the operation
        return;
    }
#endif

    webview->SetZoom((wxWebViewZoom)zoom);
}

WXD_EXPORTED void
wxd_WebView_SetZoomType(wxd_WebView_t* self, int zoomType)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return;

#ifdef __WXMSW__
    // On Windows with IE backend, zoom operations are unreliable and can
    // trigger assertion failures. Skip all zoom type changes on IE.
    wxString backendName = webview->GetClassInfo()->GetClassName();
    if (backendName.Contains("IE")) {
        // IE backend - skip zoom type changes
        return;
    }
#endif

    webview->SetZoomType((wxWebViewZoomType)zoomType);
}

WXD_EXPORTED int
wxd_WebView_RunScript(wxd_WebView_t* self, const char* javascript, char* output, int output_len)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview || !javascript)
        return -1;

    wxString script = wxString::FromUTF8(javascript);
    wxString result;
    bool success = webview->RunScript(script, &result);

    if (!success)
        return -1;

    if (output && output_len > 0) {
        return (int)wxd_cpp_utils::copy_wxstring_to_buffer(result, output, output_len);
    }

    return 0;
}

WXD_EXPORTED bool
wxd_WebView_CanCut(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->CanCut() : false;
}

WXD_EXPORTED bool
wxd_WebView_CanCopy(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->CanCopy() : false;
}

WXD_EXPORTED bool
wxd_WebView_CanPaste(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->CanPaste() : false;
}

WXD_EXPORTED void
wxd_WebView_Cut(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->Cut();
}

WXD_EXPORTED void
wxd_WebView_Copy(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->Copy();
}

WXD_EXPORTED void
wxd_WebView_Paste(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->Paste();
}

WXD_EXPORTED bool
wxd_WebView_CanUndo(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->CanUndo() : false;
}

WXD_EXPORTED bool
wxd_WebView_CanRedo(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->CanRedo() : false;
}

WXD_EXPORTED void
wxd_WebView_Undo(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->Undo();
}

WXD_EXPORTED void
wxd_WebView_Redo(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->Redo();
}

WXD_EXPORTED void
wxd_WebView_SelectAll(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->SelectAll();
}

WXD_EXPORTED bool
wxd_WebView_HasSelection(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->HasSelection() : false;
}

WXD_EXPORTED void
wxd_WebView_DeleteSelection(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->DeleteSelection();
}

WXD_EXPORTED int
wxd_WebView_GetSelectedText(wxd_WebView_t* self, char* buffer, int len)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return 0;
    return wxd_cpp_utils::copy_wxstring_to_buffer(webview->GetSelectedText(), buffer, len);
}

WXD_EXPORTED int
wxd_WebView_GetSelectedSource(wxd_WebView_t* self, char* buffer, int len)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return 0;
    return wxd_cpp_utils::copy_wxstring_to_buffer(webview->GetSelectedSource(), buffer, len);
}

WXD_EXPORTED void
wxd_WebView_ClearSelection(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->ClearSelection();
}

WXD_EXPORTED bool
wxd_WebView_IsEditable(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->IsEditable() : false;
}

WXD_EXPORTED void
wxd_WebView_SetEditable(wxd_WebView_t* self, bool enable)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->SetEditable(enable);
}

WXD_EXPORTED void
wxd_WebView_Print(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->Print();
}

// Context Menu & Dev Tools
WXD_EXPORTED void
wxd_WebView_EnableContextMenu(wxd_WebView_t* self, bool enable)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->EnableContextMenu(enable);
}

WXD_EXPORTED bool
wxd_WebView_IsContextMenuEnabled(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->IsContextMenuEnabled() : false;
}

WXD_EXPORTED void
wxd_WebView_EnableAccessToDevTools(wxd_WebView_t* self, bool enable)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->EnableAccessToDevTools(enable);
}

WXD_EXPORTED bool
wxd_WebView_IsAccessToDevToolsEnabled(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->IsAccessToDevToolsEnabled() : false;
}

WXD_EXPORTED bool
wxd_WebView_ShowDevTools(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->ShowDevTools() : false;
}

WXD_EXPORTED void
wxd_WebView_EnableBrowserAcceleratorKeys(wxd_WebView_t* self, bool enable)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->EnableBrowserAcceleratorKeys(enable);
}

WXD_EXPORTED bool
wxd_WebView_AreBrowserAcceleratorKeysEnabled(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->AreBrowserAcceleratorKeysEnabled() : false;
}

// Zoom Factor
WXD_EXPORTED float
wxd_WebView_GetZoomFactor(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return 1.0f;

#ifdef __WXMSW__
    // On Windows with IE backend, GetZoomFactor() calls GetIEOpticalZoomFactor()
    // which triggers an assertion failure. Return 1.0 as safe default.
    wxString backendName = webview->GetClassInfo()->GetClassName();
    if (backendName.Contains("IE")) {
        // IE backend - GetZoomFactor is unreliable, return 1.0 (100%)
        return 1.0f;
    }
#endif

    return webview->GetZoomFactor();
}

WXD_EXPORTED void
wxd_WebView_SetZoomFactor(wxd_WebView_t* self, float zoom)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return;

#ifdef __WXMSW__
    // On Windows with IE backend, SetZoomFactor uses optical zoom which
    // may not work reliably. Skip to avoid potential issues.
    // Use SetZoom() with discrete zoom levels instead for IE.
    wxString backendName = webview->GetClassInfo()->GetClassName();
    if (backendName.Contains("IE")) {
        // IE backend - SetZoomFactor is unreliable, ignore the call
        return;
    }
#endif

    webview->SetZoomFactor(zoom);
}

// Page Loading
WXD_EXPORTED void
wxd_WebView_SetPage(wxd_WebView_t* self, const char* html, const char* baseUrl)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview && html) {
        wxString htmlStr = wxString::FromUTF8(html);
        wxString baseUrlStr = baseUrl ? wxString::FromUTF8(baseUrl) : wxString();
        webview->SetPage(htmlStr, baseUrlStr);
    }
}

WXD_EXPORTED long
wxd_WebView_Find(wxd_WebView_t* self, const char* text, int flags)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview || !text)
        return -1;

    wxString textStr = wxString::FromUTF8(text);
    return webview->Find(textStr, flags);
}

// History
WXD_EXPORTED void
wxd_WebView_EnableHistory(wxd_WebView_t* self, bool enable)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->EnableHistory(enable);
}

// Configuration
WXD_EXPORTED bool
wxd_WebView_SetUserAgent(wxd_WebView_t* self, const char* userAgent)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview || !userAgent)
        return false;

    wxString userAgentStr = wxString::FromUTF8(userAgent);
    return webview->SetUserAgent(userAgentStr);
}

WXD_EXPORTED int
wxd_WebView_GetUserAgent(wxd_WebView_t* self, char* buffer, int len)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return 0;

    return wxd_cpp_utils::copy_wxstring_to_buffer(webview->GetUserAgent(), buffer, len);
}

WXD_EXPORTED bool
wxd_WebView_SetProxy(wxd_WebView_t* self, const char* proxy)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview || !proxy)
        return false;

    wxString proxyStr = wxString::FromUTF8(proxy);
    return webview->SetProxy(proxyStr);
}

// Advanced Scripting
WXD_EXPORTED bool
wxd_WebView_AddScriptMessageHandler(wxd_WebView_t* self, const char* name)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview || !name)
        return false;

    wxString nameStr = wxString::FromUTF8(name);
    return webview->AddScriptMessageHandler(nameStr);
}

WXD_EXPORTED bool
wxd_WebView_RemoveScriptMessageHandler(wxd_WebView_t* self, const char* name)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview || !name)
        return false;

    wxString nameStr = wxString::FromUTF8(name);
    return webview->RemoveScriptMessageHandler(nameStr);
}

WXD_EXPORTED bool
wxd_WebView_AddUserScript(wxd_WebView_t* self, const char* javascript, int injectionTime)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview || !javascript)
        return false;

    wxString scriptStr = wxString::FromUTF8(javascript);
    return webview->AddUserScript(scriptStr, (wxWebViewUserScriptInjectionTime)injectionTime);
}

WXD_EXPORTED void
wxd_WebView_RemoveAllUserScripts(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    if (webview)
        webview->RemoveAllUserScripts();
}

// Custom Scheme Handler
WXD_EXPORTED void
wxd_WebView_RegisterHandler(wxd_WebView_t* self, const char* scheme,
                            wxd_WebViewHandler_Callback callback,
                            wxd_WebViewHandler_FreeData free_data,
                            wxd_WebViewHandler_DropUserdata drop_userdata, void* userdata)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview || !scheme || !callback) {
        // Nothing will own the closure, so drop it immediately to avoid a leak.
        if (drop_userdata)
            drop_userdata(userdata);
        return;
    }

    wxString schemeStr = wxString::FromUTF8(scheme);
    wxSharedPtr<wxWebViewHandler> handler(
        new WxdRustWebViewHandler(schemeStr, callback, free_data, drop_userdata, userdata));
#ifdef __WXOSX__
    // Typball patch: a reserved scheme already has its placeholder installed in the web view
    auto& deferred = WxdDeferredHandlers();
    auto found = deferred.find(std::make_pair(webview, schemeStr));
    if (found != deferred.end())
    {
        found->second->SetTarget(handler);
        return;
    }
#endif
    webview->RegisterHandler(handler);
}

// Native Backend
WXD_EXPORTED void*
wxd_WebView_GetNativeBackend(wxd_WebView_t* self)
{
    wxWebView* webview = (wxWebView*)self;
    return webview ? webview->GetNativeBackend() : nullptr;
}

WXD_EXPORTED int
wxd_WebView_GetBackend(wxd_WebView_t* self, char* buffer, int len)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview)
        return 0;

    // Get the class name to determine the backend
    wxString backendName = webview->GetClassInfo()->GetClassName();
    return wxd_cpp_utils::copy_wxstring_to_buffer(backendName, buffer, len);
}

WXD_EXPORTED bool
wxd_WebView_IsBackendAvailable(const char* backend)
{
    wxString backendStr = backend ? wxString::FromUTF8(backend) : wxWebViewBackendDefault;
    return wxWebView::IsBackendAvailable(backendStr);
}

static const wxWebViewEvent*
AsWebViewEvent(const wxd_Event_t* event)
{
    return dynamic_cast<const wxWebViewEvent*>(reinterpret_cast<const wxEvent*>(event));
}

WXD_EXPORTED int
wxd_WebViewEvent_GetURL(const wxd_Event_t* event, char* buffer, size_t len)
{
    const wxWebViewEvent* webview_event = AsWebViewEvent(event);
    if (!webview_event)
        return -1;
    return (int)wxd_cpp_utils::copy_wxstring_to_buffer(webview_event->GetURL(), buffer, len);
}

WXD_EXPORTED int
wxd_WebViewEvent_GetTarget(const wxd_Event_t* event, char* buffer, size_t len)
{
    const wxWebViewEvent* webview_event = AsWebViewEvent(event);
    if (!webview_event)
        return -1;
    return (int)wxd_cpp_utils::copy_wxstring_to_buffer(webview_event->GetTarget(), buffer, len);
}

// Typball patch: see wxd_webview.h
WXD_EXPORTED void
wxd_WebView_RunScriptAsync(wxd_WebView_t* self, const char* javascript)
{
    wxWebView* webview = (wxWebView*)self;
    if (!webview || !javascript)
        return;
#ifdef __WXOSX__
    // wxWebViewWebKit::RunScriptAsync() wraps the script in `eval("...")` to get at its result.
    // A page whose Content-Security-Policy has no 'unsafe-eval' refuses that, so the script would
    // silently not run. Nobody reads the result here, so hand the script to WKWebView as it is
    // (plain C calls: this file is not Objective-C++).
    void* native = webview->GetNativeBackend();
    CFStringRef script =
        CFStringCreateWithCString(kCFAllocatorDefault, javascript, kCFStringEncodingUTF8);
    if (native && script)
    {
        typedef void (*EvaluateJavaScript)(id, SEL, CFStringRef, id);
        ((EvaluateJavaScript)objc_msgSend)(
            (id)native, sel_registerName("evaluateJavaScript:completionHandler:"), script, nullptr);
    }
    if (script)
        CFRelease(script);
#else
    webview->RunScriptAsync(wxString::FromUTF8(javascript));
#endif
}

// Typball patch: see wxd_webview.h
WXD_EXPORTED bool
wxd_WebView_PrintToPdf(wxd_WebView_t* self, const char* path, int paper, bool landscape,
                       wxd_WebView_PdfSavedCallback callback, void* user_data)
{
#if wxUSE_PRINTING_ARCHITECTURE
    wxWebView* webview = (wxWebView*)self;
    if (!webview || !path)
        return false;
    static const wxPaperSize papers[] = { wxPAPER_A4, wxPAPER_A3, wxPAPER_A5,
                                          wxPAPER_B5_TRANSVERSE, wxPAPER_LETTER, wxPAPER_LEGAL };
    wxPrintData data;
    data.SetPaperId(paper >= 0 && paper < (int)WXSIZEOF(papers) ? papers[paper] : wxPAPER_A4);
    data.SetOrientation(landscape ? wxLANDSCAPE : wxPORTRAIT);
    const wxString file = wxString::FromUTF8(path);
    if (callback)
    {
        // One handler per request; it ignores the results of other files and stays bound
        // (a few per session) because a handler cannot unbind itself while running.
        auto done = std::make_shared<bool>(false);
        webview->Bind(wxEVT_WEBVIEW_PDF_SAVED, [file, callback, user_data, done](wxWebViewEvent& event) {
            event.Skip();
            if (*done || event.GetURL() != file)
                return;
            *done = true;
            callback(user_data, event.GetInt() != 0);
        });
    }
    return webview->PrintToPDF(file, data);
#else
    (void)self; (void)path; (void)paper; (void)landscape; (void)callback; (void)user_data;
    return false;
#endif
}

} // extern "C"

#endif // wxdUSE_WEBVIEW
