export function wordCandidates(tsv,label){
const words=tsv.split('\n').map(line=>line.split('\t')).filter(c=>c[0]==='5'&&c.length>=12&&c[11].trim());
const wanted=label.toLowerCase().split(' ');const candidates=[];
for(let i=0;i<=words.length-wanted.length;i++){
const group=words.slice(i,i+wanted.length);
if(group.every((word,j)=>word[11].toLowerCase()===wanted[j]&&word.slice(1,5).join(':')===group[0].slice(1,5).join(':'))){const first=group[0],last=group.at(-1);candidates.push({x:(+first[6]+ +last[6]+ +last[8])/2,y:+first[7]+ +first[9]/2,right:+last[6]+ +last[8]});}
}
return candidates;
}
export function visibleChromeChild(line,attributes){const id=/^\s*(0x[0-9a-f]+)/.exec(line)?.[1];return line.includes(' - Ardia')&&attributes.includes('Map State: IsViewable')?id:undefined;}
export function passwordSaveTarget(tsv){const anchor=wordCandidates(tsv,'Not Now').sort((a,b)=>b.y-a.y)[0];const never=wordCandidates(tsv,'Never on This Site').sort((a,b)=>b.y-a.y)[0];const row=anchor||never;if(!row)return undefined;const sameRow=wordCandidates(tsv,'Save').find(candidate=>Math.abs(candidate.y-row.y)<12);return sameRow||{x:anchor?anchor.right+50:never.right+137,y:row.y,observedAdjacentButton:true};}
