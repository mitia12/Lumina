// Narrow Windows SDK boundary. All paths are validated by the Rust caller.
#define NOMINMAX
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <gdiplus.h>
#include <wrl/client.h>
#include <vector>
#include <algorithm>
#include <memory>

using Microsoft::WRL::ComPtr;

extern "C" void shell_set_taskbar_icon(HWND window) {
    // Tauri embeds the application icon as IDI_APPLICATION and sets ICON_SMALL.
    auto icon = LoadImageW(GetModuleHandleW(nullptr), IDI_APPLICATION, IMAGE_ICON, 64, 64, LR_SHARED);
    if (icon) SendMessageW(window, WM_SETICON, ICON_BIG, reinterpret_cast<LPARAM>(icon));
}

struct Apartment {
    HRESULT status = OleInitialize(nullptr);
    ~Apartment() { if (SUCCEEDED(status)) OleUninitialize(); }
};
struct GraphicsLibrary {
    ULONG_PTR token = 0;
    GraphicsLibrary() {
        Gdiplus::GdiplusStartupInput input;
        Gdiplus::GdiplusStartup(&token, &input, nullptr);
    }
    ~GraphicsLibrary() { if (token) Gdiplus::GdiplusShutdown(token); }
};
static bool graphicsReady() {
    static GraphicsLibrary library;
    return library.token != 0;
}
extern "C" int shell_thumbnail(const wchar_t* path, const wchar_t* file, int width, int height, ULONG quality) {
    Apartment apartment;
    ComPtr<IShellItemImageFactory> factory;
    if (!graphicsReady() || FAILED(SHCreateItemFromParsingName(path, nullptr, IID_PPV_ARGS(&factory)))) return 0;
    HBITMAP handle = nullptr;
    if (FAILED(factory->GetImage({width,height}, SIIGBF_THUMBNAILONLY, &handle)) || !handle) return 0;
    int success = 0;
    {
        Gdiplus::Bitmap image(handle, nullptr);
        const CLSID jpeg = {0x557cf401, 0x1a04, 0x11d3, {0x9a,0x73,0,0,0xf8,0x1e,0xf3,0x2e}};
        Gdiplus::EncoderParameters settings{};
        settings.Count = 1;
        settings.Parameter[0] = {Gdiplus::EncoderQuality, 1, Gdiplus::EncoderParameterValueTypeLong, &quality};
        success = (image.Save(file, &jpeg, &settings) == Gdiplus::Ok);
    }
    DeleteObject(handle);
    return success;
}

extern "C" int shell_trash(const wchar_t* path) {
    Apartment apartment;
    ComPtr<IFileOperation> operation;
    ComPtr<IShellItem> item;
    if (FAILED(CoCreateInstance(CLSID_FileOperation, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&operation))) ||
        FAILED(SHCreateItemFromParsingName(path, nullptr, IID_PPV_ARGS(&item)))) return 0;
    BOOL aborted = TRUE;
    return SUCCEEDED(operation->SetOperationFlags(FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOF_SILENT |
        FOF_NOCONFIRMATION | FOF_NOERRORUI | FOFX_EARLYFAILURE)) &&
        SUCCEEDED(operation->DeleteItem(item.Get(), nullptr)) && SUCCEEDED(operation->PerformOperations()) &&
        SUCCEEDED(operation->GetAnyOperationsAborted(&aborted)) && !aborted &&
        GetFileAttributesW(path) == INVALID_FILE_ATTRIBUTES && GetLastError() == ERROR_FILE_NOT_FOUND;
}

extern "C" int shell_show(const wchar_t* path) {
    Apartment apartment;
    PIDLIST_ABSOLUTE list = ILCreateFromPathW(path);
    if (!list) return 0;
    const auto hr = SHOpenFolderAndSelectItems(list, 0, nullptr, 0);
    ILFree(list);
    return SUCCEEDED(hr);
}

extern "C" int shell_files(const wchar_t* const* names, unsigned count, int drag, int image) {
    Apartment apartment;
    std::vector<PIDLIST_ABSOLUTE> items;
    for (unsigned i=0; i<count; ++i) {
        auto id = ILCreateFromPathW(names[i]);
        if (!id) break;
        items.push_back(id);
    }
    ComPtr<IShellItemArray> array;
    if (items.size()==count)
        SHCreateShellItemArrayFromIDLists(count, (PCIDLIST_ABSOLUTE*)items.data(), &array);
    for (auto id : items) ILFree(id);
    ComPtr<IDataObject> object;
    if (!array || FAILED(array->BindToHandler(nullptr, BHID_DataObject, IID_PPV_ARGS(&object)))) return -1;
    if (drag) {
        DWORD selected = 0;
        HRESULT hr = SHDoDragDrop(nullptr, object.Get(), nullptr, DROPEFFECT_MOVE | DROPEFFECT_COPY, &selected);
        return FAILED(hr) ? -1 : (hr == DRAGDROP_S_DROP ? (int)selected : 0);
    }
    if (image && count==1 && graphicsReady()) {
        Gdiplus::Bitmap bitmap(names[0]);
        if (bitmap.GetLastStatus()==Gdiplus::Ok && (UINT64)bitmap.GetWidth()*bitmap.GetHeight() <= 40000000) {
            HBITMAP handle = nullptr;
            if (bitmap.GetHBITMAP(Gdiplus::Color::White,&handle)==Gdiplus::Ok) {
                FORMATETC fmt = {CF_BITMAP, nullptr, DVASPECT_CONTENT, -1, TYMED_GDI};
                STGMEDIUM medium{}; medium.tymed = TYMED_GDI; medium.hBitmap = handle;
                if (FAILED(object->SetData(&fmt,&medium,TRUE))) DeleteObject(handle);
            }
        }
    }
    if (FAILED(OleSetClipboard(object.Get()))) return -1;
    return SUCCEEDED(OleFlushClipboard()) ? 1 : -1;
}

// MoveFileEx without REPLACE_EXISTING prevents racing another writer.
extern "C" unsigned shell_move(const wchar_t* from, const wchar_t* to) {
    return MoveFileExW(from, to, MOVEFILE_WRITE_THROUGH) ? 0 : GetLastError();
}
extern "C" void* watch_open(const wchar_t* path) {
    HANDLE h = FindFirstChangeNotificationW(path, TRUE, FILE_NOTIFY_CHANGE_FILE_NAME |
       FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE);
    return h == INVALID_HANDLE_VALUE ? nullptr : h;
}
extern "C" int watch_next(void* handle) {
    DWORD result=WaitForSingleObject(handle,400);
    if (result==WAIT_TIMEOUT) return 0;
    return result==WAIT_OBJECT_0 && FindNextChangeNotification(handle) ? 1 : -1;
}
extern "C" void watch_close(void* handle) { FindCloseChangeNotification(handle); }
