#pragma once

#include <QtGui/QImage>
#include <QtQuick/QQuickWindow>

// The whole window including dialogs, which QML's own grabToImage() cannot capture.
inline bool saveScreenshot(QQuickWindow* window, const QString& path)
{
    return window && window->grabWindow().save(path);
}
