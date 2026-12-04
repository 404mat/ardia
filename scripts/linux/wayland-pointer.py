import ctypes as c
import json
from pathlib import Path
import signal
import sys
import time
import xml.etree.ElementTree as ET
signal.alarm(230)
class Interface(c.Structure):
    pass
class Message(c.Structure):
    pass
InterfacePointer = c.POINTER(Interface)
Message._fields_ = [('name', c.c_char_p), ('signature', c.c_char_p), ('types', c.POINTER(InterfacePointer))]
Interface._fields_ = [('name', c.c_char_p), ('version', c.c_int), ('method_count', c.c_int), ('methods', c.POINTER(Message)), ('event_count', c.c_int), ('events', c.POINTER(Message))]
lib = c.CDLL('libwayland-client.so.0')
lib.wl_display_connect.argtypes = [c.c_char_p]
lib.wl_display_connect.restype = c.c_void_p
lib.wl_display_disconnect.argtypes = [c.c_void_p]
lib.wl_display_roundtrip.argtypes = [c.c_void_p]
lib.wl_display_roundtrip.restype = c.c_int
lib.wl_proxy_get_version.argtypes = [c.c_void_p]
lib.wl_proxy_get_version.restype = c.c_uint
lib.wl_proxy_marshal_flags.argtypes = [c.c_void_p, c.c_uint, InterfacePointer, c.c_uint, c.c_uint]
lib.wl_proxy_marshal_flags.restype = c.c_void_p
lib.wl_proxy_add_listener.argtypes = [c.c_void_p, c.POINTER(c.c_void_p), c.c_void_p]
lib.wl_proxy_add_listener.restype = c.c_int
interfaces = {name: Interface.in_dll(lib, name + '_interface') for name in ['wl_registry', 'wl_seat', 'wl_output']}
protocol = ET.parse(Path(__file__).with_name('virtual-pointer.xml')).getroot()
for element in protocol.findall('interface'):
    interfaces[element.attrib['name']] = Interface(element.attrib['name'].encode(), int(element.attrib['version']), 0, None, 0, None)
retained = []
for element in protocol.findall('interface'):
    methods = []
    for request in element.findall('request'):
        args = request.findall('arg')
        types = (InterfacePointer * len(args))()
        signature = request.attrib.get('since', '')
        for index, arg in enumerate(args):
            if arg.attrib.get('allow-null') == 'true':
                signature += '?'
            signature += {'uint': 'u', 'int': 'i', 'fixed': 'f', 'object': 'o', 'new_id': 'n'}[arg.attrib['type']]
            if 'interface' in arg.attrib:
                types[index] = c.pointer(interfaces[arg.attrib['interface']])
        methods.append(Message(request.attrib['name'].encode(), signature.encode(), types))
        retained.append(types)
    messages = (Message * len(methods))(*methods)
    interfaces[element.attrib['name']].method_count = len(methods)
    interfaces[element.attrib['name']].methods = messages
    retained.append(messages)
def marshal(proxy, opcode, interface=None, *args):
    descriptor = c.pointer(interfaces[interface]) if interface else None
    return lib.wl_proxy_marshal_flags(proxy, opcode, descriptor, lib.wl_proxy_get_version(proxy), 0, *args)
display = lib.wl_display_connect(None)
if not display:
    raise RuntimeError('cannot connect to isolated compositor')
def roundtrip():
    if lib.wl_display_roundtrip(display) < 0:
        raise RuntimeError('virtual pointer connection failed')
globals_found = {}
Global = c.CFUNCTYPE(None, c.c_void_p, c.c_void_p, c.c_uint, c.c_char_p, c.c_uint)
Remove = c.CFUNCTYPE(None, c.c_void_p, c.c_void_p, c.c_uint)
@Global
def global_found(data, registry, name, interface, version):
    globals_found[interface.decode()] = (name, version)
@Remove
def global_removed(data, registry, name):
    pass
listener = (c.c_void_p * 2)(c.cast(global_found, c.c_void_p), c.cast(global_removed, c.c_void_p))
try:
    registry = marshal(display, 1, 'wl_registry', c.c_void_p())
    if lib.wl_proxy_add_listener(registry, listener, None) != 0:
        raise RuntimeError('registry listener failed')
    roundtrip()
    def bind(name):
        global_name, available = globals_found[name]
        version = 1
        return marshal(registry, 0, name, c.c_uint(global_name), c.c_char_p(name.encode()), c.c_uint(version), c.c_void_p())
    manager = bind('zwlr_virtual_pointer_manager_v1')
    seat = bind('wl_seat')
    pointer = marshal(manager, 0, 'zwlr_virtual_pointer_v1', c.c_void_p(seat), c.c_void_p())
    roundtrip()
    print(json.dumps({'ready': True, 'globals': globals_found}), flush=True)
    for line in sys.stdin:
        action = json.loads(line)
        stamp = c.c_uint(int(time.monotonic() * 1000) & 0xffffffff)
        if action['action'] == 'move':
            marshal(pointer, 1, None, stamp, *[c.c_uint(action[key]) for key in ['x', 'y', 'width', 'height']])
        elif action['action'] == 'press':
            marshal(pointer, 2, None, stamp, c.c_uint(272), c.c_uint(1))
        elif action['action'] == 'release':
            marshal(pointer, 2, None, stamp, c.c_uint(272), c.c_uint(0))
        else:
            raise RuntimeError('unsupported virtual pointer action')
        marshal(pointer, 4)
        roundtrip()
        print(json.dumps({'id': action['id'], 'ok': True}), flush=True)
finally:
    lib.wl_display_disconnect(display)
