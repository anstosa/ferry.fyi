"""Expose a private notification desktop for Chromium's native Linux bridge."""

import sys

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib


class Desktop(dbus.service.Object):
    """Report notification ids only and emit a native default action on demand."""

    next_id = 1

    @dbus.service.method("org.freedesktop.Notifications", in_signature="", out_signature="as")
    def GetCapabilities(self):
        return ["body", "actions", "persistence"]

    @dbus.service.method("org.freedesktop.Notifications", in_signature="", out_signature="ssss")
    def GetServerInformation(self):
        return ("Ferry FYI fixture", "fixture", "1.0", "1.2")

    @dbus.service.method("org.freedesktop.Notifications", in_signature="susssasa{sv}i", out_signature="u")
    def Notify(self, app, replaces, icon, summary, body, actions, hints, timeout):
        notification_id = int(replaces) or self.next_id
        # allocate a new id only for a new desktop notification
        if not replaces:
            self.next_id += 1
        print("notify", notification_id, int("default" in actions), flush=True)
        return notification_id

    @dbus.service.method("org.freedesktop.Notifications", in_signature="u")
    def CloseNotification(self, notification_id):
        self.NotificationClosed(notification_id, 3)

    @dbus.service.signal("org.freedesktop.Notifications", signature="uu")
    def NotificationClosed(self, notification_id, reason):
        pass

    @dbus.service.signal("org.freedesktop.Notifications", signature="us")
    def ActionInvoked(self, notification_id, action):
        pass


DBusGMainLoop(set_as_default=True)
session = dbus.SessionBus()
name = dbus.service.BusName("org.freedesktop.Notifications", bus=session, do_not_queue=True)
desktop = Desktop(name, "/org/freedesktop/Notifications")
loop = GLib.MainLoop()


def handle_input(stream, _condition):
    """Emit a default click only when the runner names a fixture notification."""
    line = stream.readline().strip()
    # stop when the runner closes its pipe
    if not line:
        loop.quit()
        return False
    desktop.ActionInvoked(dbus.UInt32(int(line)), "default")
    return True


GLib.io_add_watch(sys.stdin, GLib.PRIORITY_DEFAULT, GLib.IO_IN | GLib.IO_HUP, handle_input)
print("ready", flush=True)
loop.run()
