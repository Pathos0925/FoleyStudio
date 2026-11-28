@echo off
rem Drag a folder of rendered frames (or a video file) onto this file to make an
rem instantly-scrubbable video next to it. See make_scrub_video.py for options.
if "%~1"=="" (
    echo Drag a folder of numbered frames, or a video file, onto this file.
    pause
    exit /b 1
)
python "%~dp0make_scrub_video.py" %*
echo.
pause
