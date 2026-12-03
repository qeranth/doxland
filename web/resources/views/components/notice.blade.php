@props(['type' => 'info'])
@php
    $kind = in_array($type, ['ok', 'error', 'info'], true) ? $type : 'info';
    $prefix = ['ok' => '[+]', 'error' => '[!]', 'info' => '[*]'][$kind];
@endphp
<p {{ $attributes->class(['notice', 'notice-'.$kind]) }} role="{{ $kind === 'error' ? 'alert' : 'status' }}">{{ $prefix }} {{ $slot }}</p>
