@if (is_array(session('notice')) && is_string(session('notice')['text'] ?? null))
<x-notice :type="in_array(session('notice')['type'] ?? null, ['ok', 'error', 'info'], true) ? session('notice')['type'] : 'info'">{{ session('notice')['text'] }}</x-notice>
@endif
@yield('content')
