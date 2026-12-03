@use('App\View\When')
@props(['at', 'future' => false, 'focus' => false])
{{ When::html($at, $future === true, $focus === true) }}
