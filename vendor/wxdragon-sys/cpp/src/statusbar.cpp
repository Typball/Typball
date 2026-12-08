#include <wx/wxprec.h>
#include <wx/wx.h>
#include "wx/statusbr.h"
#include "wx/window.h" // Base class
#include "wx/string.h" // For wxString conversions
#include "wxdragon.h"

// Typball patch: wxd_StatusBar_GetTextColour (下) のための準備
#ifdef __WXOSX_COCOA__
#include "wx/dialog.h"
#include "wx/toplevel.h"
#include "wx/osx/private.h"

namespace {

// wxStatusBarMac が欄の文字に使う色は private のメンバーにしか無い。
// 明示的なインスタンス化の引数にはアクセス制限がかからないので、そこでメンバーへのポインタを取り出す
template <typename Tag, typename Tag::type Member> struct WxdExpose {
    friend typename Tag::type WxdMember(Tag) { return Member; }
};
struct WxdTextActive {
    typedef wxColour wxStatusBar::*type;
    friend type WxdMember(WxdTextActive);
};
struct WxdTextInactive {
    typedef wxColour wxStatusBar::*type;
    friend type WxdMember(WxdTextInactive);
};
template struct WxdExpose<WxdTextActive, &wxStatusBar::m_textActive>;
template struct WxdExpose<WxdTextInactive, &wxStatusBar::m_textInactive>;

// wxStatusBarMac::OnPaint と同じ判定: このバーのウィンドウが (シートを挟んででも) キーウィンドウか
bool
WxdStatusBarIsKey(wxStatusBar* bar)
{
    wxTopLevelWindow* tlw = wxDynamicCast(bar->MacGetTopLevelWindow(), wxTopLevelWindow);
    wxNonOwnedWindow* direct = wxNonOwnedWindow::GetFromWXWindow(wxOSXGetKeyWindow());
    wxWindow* key = direct ? direct->MacGetTopLevelWindow() : nullptr;
    while (key && key != tlw) {
        wxDialog* dlg = wxDynamicCast(key, wxDialog);
        if (dlg && dlg->GetModality() == wxWindowMode::WindowModal)
            key = dlg->GetParent();
        else
            break;
    }
    return tlw == key;
}

} // namespace
#endif

extern "C" {

WXD_EXPORTED wxd_StatusBar_t*
wxd_StatusBar_Create(wxd_Window_t* parent, wxd_Id id, wxd_Style_t style)
{
    wxWindow* parentWin = (wxWindow*)parent;
    // TODO: Add runtime check to ensure parent is actually a wxFrame?
    // For now, assume the Rust wrapper enforces this.
    wxStatusBar* statusBar = new wxStatusBar(parentWin, id, style);
    return (wxd_StatusBar_t*)statusBar;
}

WXD_EXPORTED void
wxd_StatusBar_SetFieldsCount(wxd_StatusBar_t* self, int count)
{
    wxStatusBar* statusBar = (wxStatusBar*)self;
    if (statusBar) {
        // Need to cast count to unsigned
        statusBar->SetFieldsCount(static_cast<unsigned int>(count));
    }
}

WXD_EXPORTED void
wxd_StatusBar_SetStatusText(wxd_StatusBar_t* self, const char* text, int fieldIndex)
{
    wxStatusBar* statusBar = (wxStatusBar*)self;
    if (statusBar) {
        statusBar->SetStatusText(wxString::FromUTF8(text ? text : ""), fieldIndex);
    }
}

WXD_EXPORTED void
wxd_StatusBar_SetStatusWidths(wxd_StatusBar_t* self, int count, const int* widths)
{
    wxStatusBar* statusBar = (wxStatusBar*)self;
    if (statusBar && count > 0 && widths) {
        // wxWidgets takes count and a pointer to int array
        statusBar->SetStatusWidths(count, widths);
    }
}

WXD_EXPORTED void
wxd_StatusBar_PushStatusText(wxd_StatusBar_t* self, const char* text, int fieldIndex)
{
    wxStatusBar* statusBar = (wxStatusBar*)self;
    if (statusBar) {
        statusBar->PushStatusText(wxString::FromUTF8(text ? text : ""), fieldIndex);
    }
}

WXD_EXPORTED void
wxd_StatusBar_PopStatusText(wxd_StatusBar_t* self, int fieldIndex)
{
    wxStatusBar* statusBar = (wxStatusBar*)self;
    if (statusBar) {
        statusBar->PopStatusText(fieldIndex);
    }
}

WXD_EXPORTED wxd_Rect
wxd_StatusBar_GetFieldRect(wxd_StatusBar_t* self, int fieldIndex)
{
    wxd_Rect rect = {0, 0, 0, 0};
    wxStatusBar* statusBar = (wxStatusBar*)self;
    if (!statusBar) return rect;
    wxRect r;
    if (statusBar->GetFieldRect(fieldIndex, r)) {
        rect.x = r.x; rect.y = r.y; rect.width = r.width; rect.height = r.height;
    }
    return rect;
}

WXD_EXPORTED int
wxd_StatusBar_GetFieldsCount(wxd_StatusBar_t* self)
{
    wxStatusBar* statusBar = (wxStatusBar*)self;
    return statusBar ? static_cast<int>(statusBar->GetFieldsCount()) : 0;
}

WXD_EXPORTED void
wxd_StatusBar_SetStatusStyles(wxd_StatusBar_t* self, int count, const int* styles)
{
    wxStatusBar* statusBar = (wxStatusBar*)self;
    if (statusBar && count > 0 && styles) {
        statusBar->SetStatusStyles(count, styles);
    }
}

WXD_EXPORTED void
wxd_StatusBar_SetMinHeight(wxd_StatusBar_t* self, int height)
{
    wxStatusBar* statusBar = (wxStatusBar*)self;
    if (statusBar) {
        statusBar->SetMinHeight(height);
    }
}

// Typball patch
WXD_EXPORTED wxd_Colour_t
wxd_StatusBar_GetTextColour(wxd_StatusBar_t* self)
{
    wxStatusBar* statusBar = (wxStatusBar*)self;
    if (!statusBar) return { 0, 0, 0, 255 };
    wxColour colour = statusBar->GetForegroundColour();
#ifdef __WXOSX_COCOA__
    colour = statusBar->*(WxdStatusBarIsKey(statusBar) ? WxdMember(WxdTextActive())
                                                       : WxdMember(WxdTextInactive()));
#endif
    return { colour.Red(), colour.Green(), colour.Blue(), colour.Alpha() };
}

// No wxd_StatusBar_Destroy needed, frame manages lifetime when SetStatusBar is called.

} // extern "C"