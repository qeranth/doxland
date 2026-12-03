@extends('layouts.embed')
@php
    $embedStatus = in_array($status ?? null, [404, 410, 429, 503], true) ? $status : 404;
@endphp

@section('title', __('common.embed.errors.'.$embedStatus))

@section('content')
<p class="embed-error" role="status">[{{ $embedStatus }}] {{ __('common.embed.errors.'.$embedStatus) }}</p>
@endsection
