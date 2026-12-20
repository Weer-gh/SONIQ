# Проверка сборки

Запустите из корня проекта.

```sh
./gradlew :app:testDebugUnitTest :app:assembleRelease
```

[Модульные тесты](../app/src/test/java/studio/pureblack/CollectionTest.kt) проверяют в том числе группировку альбомов. Для [тестов Android](../app/src/androidTest/java/studio/pureblack) подключите тестовый эмулятор и выполните `./gradlew :app:connectedDebugAndroidTest`. Тесты создают записи в MediaStore.

[Тестовые FLAC](../fixtures) содержат синтезированные звуки и процедурные обложки. [Генератор](../tools/generate_fixtures.py) требует Python с numpy, Pillow, soundfile и mutagen.

SHA-256 опубликованного SONIQ-1.15-release.apk

```
229fa5979cf185c31287756542e9cbd9b94d14c52466b54c99d3cd60697e010e
```
