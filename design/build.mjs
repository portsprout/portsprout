// Run from any directory with Node 18+, Inkscape 1.2+ and ImageMagick 6.
// Install the included Space Grotesk and DM Mono fonts before exporting.
import { readFileSync as read, writeFileSync as write, unlinkSync } from 'node:fs';
import { execFileSync as run } from 'node:child_process';
import { fileURLToPath } from 'node:url';
process.chdir(fileURLToPath(new URL('.', import.meta.url)));

const ink = '#191529', signal = '#ff622d', frost = '#f6f5fb', lilac = '#b9b2ff';
const geometry = read('mark.svg','utf8').match(/<path[^>]+\/>/)[0];
const mark = (x,y,size,fill=signal) =>
  `<g transform="translate(${x} ${y}) scale(${size/96})" fill="${fill}">${geometry}</g>`;
const text = (x,y,size,fill,str,mono=false,anchor='start') =>
  `<text x="${x}" y="${y}" text-anchor="${anchor}" font-family="${mono?'DM Mono':'Space Grotesk'}" font-size="${size}" font-weight="${mono?400:700}" letter-spacing="${size*(mono ? .026 : -.052)}" fill="${fill}">${str}</text>`;
const svg = (w,h,body,title) =>
  `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}"><title>${title}</title>${body}</svg>\n`;
function outline(name,art) {
  write('export.tmp.svg',art);
  run('inkscape',['export.tmp.svg','--export-text-to-path','--export-plain-svg','--export-filename='+name+'.svg']);
  unlinkSync('export.tmp.svg');
}
function png(name,w) {
  run('inkscape',[name+'.svg','-w',String(w),'-o',name+'.png']);
  run('convert',[name+'.png','-strip',name+'.png']);
}
const wordmark = (color) => mark(0,5,90)+text(106,78,94,color,'Portsprout');
outline('logo',svg(580,106,wordmark(ink),'Portsprout'));
outline('logo-inverse',svg(580,106,wordmark(frost),'Portsprout'));
write('avatar.svg',svg(144,144,`<rect width="144" height="144" fill="${signal}"/>`+mark(23,24,96,ink),'Portsprout'));
png('avatar',768);
png('mark',512);
png('logo',1160);
const glyphs = {
  wifi:'M2 8Q12 -1 22 8M5.5 12Q12 6 18.5 12M9 16Q12 13 15 16M12 20v.2',
  ethernet:'M3 4H21V16H16V20H8V16H3ZM7 4V8M12 4V8M17 4V8',
  power:'M14 2 4 14H11L10 22 20 10H13Z',
  usb:'M7 3H17V10H7ZM5 10H19V18H5ZM10 18V22M14 18V22M10 6V7M14 6V7',
  route:'M8 6H16Q21 6 21 11T16 16H3M7 12 3 16 7 20M8 6A3 3 0 1 1 2 6 3 3 0 0 1 8 6Z',
  chip:'M5 5H19V19H5ZM9 9H15V15H9ZM9 2V5M15 2V5M9 19V22M15 19V22M2 9H5M2 15H5M19 9H22M19 15H22',
  terminal:'M3 6 9 12 3 18M12 18H21',
  link:'M8 10 5 10A5 5 0 0 0 5 20H8M16 14H18A5 5 0 0 0 18 4H16M8 16 16 8',
  check:'M4 12 10 18 20 6',
  pause:'M8 5V19M16 5V19',
  arrow:'M4 12H20M13 5 20 12 13 19',
  download:'M12 3V15M7 10 12 15 17 10M4 15V20H20V15'
};
const stroke='fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"';
const icons=Object.entries(glyphs).map(([id,path])=>`  <symbol id="${id}" viewBox="0 0 24 24"><path ${stroke} d="${path}"/></symbol>`).join('\n');
write('icons.svg',`<svg xmlns="http://www.w3.org/2000/svg">\n${icons}\n</svg>\n`);
// Each panel is one third of the original concept sheet.
const width=1440;
const labels=['Air','Jack','Volt'];
const details=['WI-FI  /  USB POWER','ETHERNET  /  USB-C','ETHERNET  /  POE'];
const header = `<rect width="1440" height="800" fill="${ink}"/><g transform="translate(48,36)">${wordmark(frost)}</g>`
  +text(1386,79,31,frost,'How small can a subnet router be?',false,'end')
  +text(1386,117,18,lilac,'OPEN SOURCE  /  EMBEDDED RUST',true,'end');
const panels = '<image x="0" y="176" width="1440" height="480" xlink:href="concepts.jpg"/>';
const captions = labels.map((label,i)=>{
  const left=i*480+52;
  const icon = ['wifi','ethernet','power'][i];
  return `<g style="color:${signal}" transform="translate(${left},690) scale(1.47)"><path ${stroke} d="${glyphs[icon]}"/></g>`
    +text(left+54,720,39,frost,label)+text(left,762,20,lilac,details[i],true);
}).join('');
outline('banner',svg(width,800,header+panels+captions,'Portsprout • Air, Jack and Volt concepts'));
const share = `<rect width="1440" height="720" fill="${ink}"/><g transform="translate(78 68)">${wordmark(frost)}</g>`
  +text(1358,109,33,frost,'How small can a subnet router be?',false,'end')
  +text(1358,153,19,lilac,'OPEN SOURCE  /  EMBEDDED RUST',true,'end')
  +'<image x="0" y="240" width="1440" height="480" xlink:href="concepts.jpg"/>';
outline('social',svg(1440,720,share,'Portsprout • Open source subnet router concepts'));
for(const [name,w] of [['banner',2160],['social',1280]]) {
  png(name,w);
  run('convert',[name+'.png','-strip','-sampling-factor','4:4:4','-quality','92',name+'.jpg']);
  unlinkSync(name+'.png');
}
const guide = read('index.html','utf8');
const sprite = '<svg style="position:absolute;width:0;height:0" aria-hidden="true" xmlns="http://www.w3.org/2000/svg">\n'+icons+'\n</svg>';
write('index.html',guide.replace(/<svg style="position:absolute;width:0;height:0"[^>]*>[^]*?<\/svg>/,sprite));
