@use('App\Support\I18n\Locales')
@php
    $embedLocale = app(Locales::class)->get(app()->getLocale());
@endphp
<!DOCTYPE html>
<html lang="{{ $embedLocale->lang }}" dir="{{ $embedLocale->dir }}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark">
<meta name="referrer" content="no-referrer">
<meta name="robots" content="noindex, nofollow">
<base target="_blank">
<title>@yield('title') - doxland</title>
@vite('resources/css/embed.css')
</head>
<body class="embed">
@yield('content')
</body>
</html>
