@props(['danger' => false, 'primary' => false, 'type' => 'submit'])
<button type="{{ $type === 'button' ? 'button' : 'submit' }}" {{ $attributes->class(['btn', 'primary' => $primary === true, 'danger' => $danger === true]) }}>[&nbsp;{{ $slot }}&nbsp;]</button>
